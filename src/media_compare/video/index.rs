// Per-run, cross-video index. Posting lists refer to compact observations,
// never duplicate the full grids or hold references into the caller's Vec.
use super::*;

struct Observation {
    bits: u64,
    owner: u32,
    frame: u16,
    mean: u8,
    contrast: u8,
}

struct IndexedVideo {
    id: usize,
    frames: usize,
}

pub struct SearchIndex {
    mode: u32,
    videos: Vec<IndexedVideo>,
    views: Vec<Observation>,
    postings: HashMap<u32, Vec<u32>>,
    unindexed: Vec<usize>,
}

// Independent slices of the same ordinal fingerprint used in anchors().
// The fast path favours fewer, longer keys.
fn global_keys(bits: u64, fast: bool) -> impl Iterator<Item = u32> {
    let n = if fast { 3 } else { 5 };
    let mask = if fast { 0x1ffff } else { 0x7fff };
    (0..n).map(move |band| (band << 17) | (bits.rotate_right(band * 13) as u32 & mask))
}

#[derive(Clone, Default)]
struct SequenceEvidence {
    recent: [(u16, u16); 6],
    count: usize,
    accepted: bool,
}

impl SequenceEvidence {
    // Two distinct frames must progress in the same temporal direction.
    // The origin is deliberately unconstrained: a short clip may start
    // anywhere in the longer video. Accommodate both directions of 2x speed.
    fn observe(&mut self, query: u16, prior: u16, tiny: bool, fast: bool, distance: u32) -> bool {
        if self.accepted {
            return false;
        }
        let mut same_time = 0;
        for &(q, p) in &self.recent[..self.count.min(self.recent.len())] {
            if q == query {
                if p == prior {
                    return false;
                }
                same_time += 1;
                continue;
            }
            let dq = i32::from(query) - i32::from(q);
            let dp = i32::from(prior) - i32::from(p);
            if dp.signum() != dq.signum() {
                continue;
            }
            let (dq, dp) = (dq.abs(), dp.abs());
            if dp <= 2 * dq + 1 && dq <= 2 * dp + 1 {
                self.accepted = true;
                return true;
            }
        }
        if tiny || (!fast && distance <= 3) {
            self.accepted = true;
            return true;
        }
        if same_time < 2 {
            let next = self.count % self.recent.len();
            self.recent[next] = (query, prior);
            self.count += 1;
        }
        false
    }
}

impl SearchIndex {
    pub fn new(mode: u32) -> Self {
        Self {
            mode,
            videos: Vec::new(),
            views: Vec::new(),
            postings: HashMap::new(),
            unindexed: Vec::new(),
        }
    }

    pub fn insert(&mut self, id: usize, sig: &Signature) {
        if self.mode == 0
            || sig.frames.len() > u16::MAX as usize
            || self.views.len().saturating_add(sig.frames.len() * SCALES) > u32::MAX as usize
            || self.videos.len() >= u32::MAX as usize
        {
            self.unindexed.push(id);
            return;
        }
        let owner = self.videos.len() as u32;
        self.videos.push(IndexedVideo {
            id,
            frames: sig.frames.len(),
        });
        for (i, frame) in sig.frames.iter().enumerate() {
            if !frame.anchor {
                continue;
            }
            // Insert all scales consecutively; position % SCALES is the scale.
            for g in &frame.views {
                let pos = self.views.len() as u32;
                self.views.push(Observation {
                    bits: g.bits,
                    owner,
                    frame: i as u16,
                    mean: g.mean as u8,
                    contrast: g.contrast as u8,
                });
                for key in global_keys(g.bits, self.mode == 2) {
                    self.postings.entry(key).or_default().push(pos);
                }
            }
        }
    }

    pub fn candidates(&self, sig: &Signature, control: &Control) -> Result<Vec<usize>, String> {
        control.check()?;
        let mut selected = self.unindexed.clone();
        if sig.frames.len() > u16::MAX as usize {
            selected.extend(self.videos.iter().map(|v| v.id));
            return Ok(selected);
        }
        // Owners are dense slots, independent of the caller's file IDs.
        let mut evidence = vec![SequenceEvidence::default(); self.videos.len()];
        let all = selected.len() + self.videos.len();
        let fast = self.mode == 2;
        let interval = if sig.duration <= 16. {
            0.
        } else if fast {
            4.
        } else {
            2.
        };
        let mut next = 0.;
        'frames: for (i, frame) in sig.frames.iter().enumerate() {
            if i % 32 == 0 {
                control.check()?;
            }
            if !frame.anchor {
                continue;
            }
            let coarse = frame.time >= next;
            if coarse {
                next = frame.time + interval;
            }
            if fast && !coarse {
                continue;
            }

            // Between coarse probes, the balanced pass tries only the full
            // frame. The earlier movie retains dense anchors at all scales.
            for (scale, g) in frame.views.iter().enumerate() {
                if !coarse && scale != 0 {
                    break;
                }
                for key in global_keys(g.bits, fast) {
                    let Some(list) = self.postings.get(&key) else {
                        continue;
                    };
                    // Downsample high-frequency patterns uniformly instead of
                    // selecting only the first movies encountered in a scan.
                    let stride = list.len().div_ceil(if fast { 512 } else { 2048 }).max(1);
                    for &pos in list.iter().step_by(stride) {
                        if scale != 0 && pos as usize % SCALES != 0 {
                            continue;
                        }
                        let obs = &self.views[pos as usize];
                        let state = &mut evidence[obs.owner as usize];
                        if state.accepted {
                            continue;
                        }
                        if (i16::from(obs.mean) - g.mean).abs() > 32
                            || (i16::from(obs.contrast) - g.contrast).abs() > 21
                        {
                            continue;
                        }
                        let distance = (obs.bits ^ g.bits).count_ones();
                        if distance > if fast { 12 } else { 17 } {
                            continue;
                        }
                        let video = &self.videos[obs.owner as usize];
                        let tiny = video.frames.min(sig.frames.len()) <= 8;
                        if state.observe(i as u16, obs.frame, tiny, fast, distance) {
                            selected.push(video.id);
                            if selected.len() == all {
                                break 'frames;
                            }
                        }
                    }
                }
            }
        }
        selected.sort_unstable();
        selected.dedup();
        Ok(selected)
    }
}

#[cfg(test)]
mod video_lookup_tests {
    use super::*;

    #[test]
    fn video_band_ranges_match_binary_search() {
        let keys = (BANDS << BAND_BITS) as u64;
        for n in [0u64, 90, 3_000, 420_000] {
            let mut rows: Vec<_> = (0..n)
                .map(|i| {
                    let key = if i % 9 == 0 {
                        keys - 1
                    } else {
                        i * 23531 % keys
                    };
                    (key << 32) | (n - i)
                })
                .collect();
            rows.sort_unstable();
            let index = BandIndex::new(rows.clone());
            for k in 0..keys {
                let key = k << 32;
                let lo = rows.partition_point(|&p| p < key);
                let hi = rows.partition_point(|&p| p < key + (1u64 << 32));
                assert_eq!(index.lookup(key), &rows[lo..hi], "size {n}, band {k}");
            }
        }
    }

    #[test]
    fn video_candidates_keep_same_owners() {
        fn video(prefix: &[u64]) -> Signature {
            let mut frames = Vec::new();
            let mut rows = Vec::new();
            let mut prev = None;
            for i in 0..12 {
                let mut g = grid_from_channels([90; 64], [0; 32]);
                g.contrast = 15;
                g.bits = prefix.get(i).copied().unwrap_or(u64::MAX);
                add_frame(
                    &mut frames,
                    &mut rows,
                    &mut prev,
                    i as f64 * 8.,
                    [g.clone(), g.clone(), g],
                );
            }
            Signature {
                duration: 96.,
                step: 8.,
                frames,
                index: BandIndex::new(rows),
            }
        }
        let query = video(&[0; 12]);
        let near = 15 << 21;
        for mode in [1, 2] {
            let mut index = SearchIndex::new(mode);
            index.insert(32, &query);
            index.insert(31, &video(&[]));
            index.insert(42, &video(&[near]));
            index.insert(22, &video(&[0]));
            index.insert(20, &video(&[near, near]));
            index.unindexed.push(40);
            // Repeated observations of the same frame never count as a sequence.
            // A single exact observation qualifies only in balanced mode.
            let expected = if mode == 1 {
                vec![20, 22, 32, 40]
            } else {
                vec![20, 32, 40]
            };
            assert_eq!(
                index.candidates(&query, &Control::default()).unwrap(),
                expected
            );
        }
    }
}
