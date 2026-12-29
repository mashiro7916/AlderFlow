//! Content-based video matching. A signature contains no decoder or file handles.
use crate::space::Control;
use crate::video_decode::Samples;
use std::collections::HashMap;

const SCALES: usize = 3;
const BANDS: usize = 6;
const BAND_BITS: u32 = 13;
const MAX_BUCKET: usize = 48;
const MAX_ANCHORS: usize = 8;
const MAX_LINES: usize = 24;

pub struct Signature {
    duration: f64,
    step: f64,
    frames: Vec<Frame>,
    // Upper half is a band ID and key, lower half a frame and scale.
    index: BandIndex,
}

// Keep the original sorted order (including ties) so even heavily sampled
// buckets use the same stride as before. Each prefix has a cheap negative
// filter: masked collisions still go through the exact range lookup.
#[derive(Clone, Copy, Default)]
struct BandBucket {
    start: usize,
    mask: u64,
}

struct BandIndex {
    items: Box<[u64]>,
    buckets: Box<[BandBucket]>,
    shift: u32,
}

impl BandIndex {
    fn new(mut items: Vec<u64>) -> Self {
        items.sort_unstable();
        // Scale the directory with the actual number of postings. Short
        // videos don't pay for an array covering every possible band.
        let mut shift = 0;
        let mut count = BANDS << BAND_BITS;
        while count > BANDS && count > items.len() / 8 {
            count >>= 1;
            shift += 1;
        }
        let mut buckets = vec![BandBucket::default(); count + 1];
        for &p in &items {
            let k = (p >> 32) as usize;
            let b = &mut buckets[k >> shift];
            b.start += 1;
            b.mask |= 1u64 << (k & 63);
        }
        let mut offset = 0;
        for b in &mut buckets {
            let len = b.start;
            b.start = offset;
            offset += len;
        }
        Self {
            items: items.into_boxed_slice(),
            buckets: buckets.into_boxed_slice(),
            shift,
        }
    }

    fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[inline]
    fn lookup(&self, key: u64) -> &[u64] {
        let k = (key >> 32) as usize;
        let pos = k >> self.shift;
        let bucket = &self.buckets[pos];
        if bucket.mask & (1u64 << (k & 63)) == 0 {
            return &[];
        }
        let block = &self.items[bucket.start..self.buckets[pos + 1].start];
        if self.shift == 0 {
            return block;
        }
        let lo = block.partition_point(|&p| p < key);
        let tail = &block[lo..];
        let hi = key + (1u64 << 32);
        if tail.first().is_none_or(|&p| p >= hi) {
            return &[];
        }
        if tail.get(1).is_none_or(|&p| p >= hi) {
            return &tail[..1];
        }
        &tail[..tail.partition_point(|&p| p < hi)]
    }
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub percent: f32,
    pub a_start: f64,
    pub a_end: f64,
    pub b_start: f64,
    pub b_end: f64,
    pub a_duration: f64,
    pub b_duration: f64,
    pub full: bool,
    pub reason: String,
}

struct Frame {
    time: f64,
    views: [Grid; SCALES],
    useful: bool,
    anchor: bool,
}

#[derive(Clone)]
struct Grid {
    y: [u8; 64],
    chroma: [i8; 32],
    mean: i16,
    contrast: i16,
    bits: u64,
}

// Average pixels before making ordinal comparisons. The two tighter windows
// let an uncropped frame match a modest centre crop or a trimmed border.
fn grid(rgb: &[u8], inset: usize) -> Grid {
    let mut y = [0u8; 64];
    let mut chroma = [0i8; 32];
    let mut uv = [0i32; 32];
    let edge = |i: usize| inset + ((32 - 2 * inset) * i + 4) / 8;
    for row in 0..8 {
        for col in 0..8 {
            let mut r = 0i32;
            let mut g = 0i32;
            let mut b = 0i32;
            let mut n = 0i32;
            for sy in edge(row)..edge(row + 1) {
                for sx in edge(col)..edge(col + 1) {
                    let k = (sy * 32 + sx) * 3;
                    r += rgb[k] as i32;
                    g += rgb[k + 1] as i32;
                    b += rgb[k + 2] as i32;
                    n += 1;
                }
            }
            let luma = (77 * r + 150 * g + 29 * b + n * 128) / (256 * n);
            y[row * 8 + col] = luma as u8;
            let c = (row / 2 * 4 + col / 2) * 2;
            uv[c] += b / n - luma;
            uv[c + 1] += r / n - luma;
        }
    }
    for (dst, val) in chroma.iter_mut().zip(uv) {
        *dst = (val / 8).clamp(-127, 127) as i8;
    }
    grid_from_channels(y, chroma)
}

fn grid_from_channels(y: [u8; 64], chroma: [i8; 32]) -> Grid {
    let mean = (y.iter().map(|&p| i32::from(p)).sum::<i32>() + 32) / 64;
    let mut deviation = 0;
    let mut bits = 0u64;
    for (i, &p) in y.iter().enumerate() {
        deviation += (i32::from(p) - mean).abs();
        let j = (i * 29 + 11) & 63;
        if i16::from(p) > i16::from(y[j]) + 2 {
            bits |= 1u64 << ((i * 23) & 63);
        }
    }
    Grid {
        y,
        chroma,
        bits,
        mean: mean as i16,
        contrast: (deviation / 64) as i16,
    }
}

fn band(bits: u64, n: usize) -> u64 {
    let slice = bits.rotate_right((n * 11) as u32) & ((1u64 << BAND_BITS) - 1);
    (((n as u64) << BAND_BITS) | slice) << 32
}

fn changed(a: &Grid, b: &Grid) -> bool {
    if (a.mean - b.mean).abs() >= 8 {
        return true;
    }
    let delta: u32 =
        a.y.iter()
            .zip(&b.y)
            .map(|(&x, &y)| x.abs_diff(y) as u32)
            .sum();
    delta >= 64 * 6 || (delta >= 64 * 3 && (a.bits ^ b.bits).count_ones() >= 7)
}

pub fn signature(samples: Samples, step: f64) -> Result<Signature, String> {
    let Samples {
        duration,
        times,
        frames: pixels,
        ..
    } = samples;
    if !duration.is_finite() || duration <= 0. || !step.is_finite() || step <= 0. {
        return Err("影片長度或取樣間隔無效".into());
    }
    if times.len() != pixels.len() || times.is_empty() || times.len() > (u32::MAX as usize) / SCALES
    {
        return Err("影片取樣數量無效，無法建立比對特徵".into());
    }
    let mut frames: Vec<Frame> = Vec::with_capacity(times.len());
    let mut index = Vec::new();
    let mut previous: Option<usize> = None;
    for (time, bytes) in times.into_iter().zip(pixels) {
        if bytes.len() != 32 * 32 * 3
            || !time.is_finite()
            || time < 0.
            || time >= duration
            || frames.last().is_some_and(|f| f.time >= time)
        {
            return Err("影片影格格式或時間戳無效，無法建立比對特徵".into());
        }
        let views = [grid(&bytes, 0), grid(&bytes, 2), grid(&bytes, 4)];
        add_frame(&mut frames, &mut index, &mut previous, time, views);
    }
    Ok(Signature {
        duration,
        frames,
        step,
        index: BandIndex::new(index),
    })
}

impl Signature {
    /// Rebuild anchors on the coarser grid, exactly as if it had been decoded
    /// independently. A finer cached grid can only serve exact integer strides.
    pub(crate) fn resample(
        &self,
        step: f64,
        window: Option<crate::video_decode::Window>,
    ) -> Option<Self> {
        let stride = (step / self.step).round() as usize;
        if stride < 1 || (self.step * stride as f64 - step).abs() > 1e-7 {
            return None;
        }
        let mut frames = Vec::new();
        let mut index = Vec::new();
        let mut previous = None;
        let (start, count) = window.map_or((0, usize::MAX), |w| (w.first, w.end - w.first));
        for f in self.frames.iter().step_by(stride).skip(start).take(count) {
            if (f.time - (start + frames.len()) as f64 * step).abs() > 1e-6 {
                return None;
            }
            add_frame(
                &mut frames,
                &mut index,
                &mut previous,
                f.time,
                f.views.clone(),
            );
        }
        let sig = Self {
            duration: self.duration,
            step,
            frames,
            index: BandIndex::new(index),
        };
        window.is_none_or(|w| sig.covers(w, step)).then_some(sig)
    }

    pub(crate) fn covers(&self, w: crate::video_decode::Window, step: f64) -> bool {
        self.duration == w.duration
            && self.step == step
            && self.frames.len() == w.end - w.first
            && self
                .frames
                .iter()
                .enumerate()
                .all(|(i, f)| f.time == (w.first + i) as f64 * step)
    }
}

/// Fast mode only. Preserve all supported offsets (including repeated clips)
/// inside a padded interval of the *original* timeline. Ambiguous or diffuse
/// evidence falls back to the normal full pass, as does a failed fine match.
pub(crate) fn clip_window(
    a: &Signature,
    b: &Signature,
    step: f64,
    min_percent: f32,
    control: &Control,
) -> Result<Option<(bool, crate::video_decode::Window)>, String> {
    let first_short = a.duration <= b.duration;
    let (short, long) = if first_short { (a, b) } else { (b, a) };
    if short.frames.len() < 4 || long.duration < 60. || long.duration < short.duration * 2. {
        return Ok(None);
    }
    let anchors = anchors(short, long, (min_percent - 10.).clamp(70., 90.), control)?;
    let mut offsets = HashMap::<i64, usize>::new();
    let mut prev = None;
    let mut count = 0;
    for pair in anchors {
        if prev != Some(pair.a) {
            count = 0;
            prev = Some(pair.a);
        }
        count += 1;
        if count == MAX_ANCHORS {
            return Ok(None);
        }
        let offset = long.frames[pair.b].time - short.frames[pair.a].time;
        *offsets
            .entry((offset / long.step).round() as i64)
            .or_default() += 1;
    }
    let mut low = long.duration;
    let mut high = 0_f64;
    for (bin, votes) in offsets {
        if votes < 2 {
            continue;
        }
        let offset = bin as f64 * long.step;
        low = low.min(offset - 2. * long.step);
        high = high.max(offset + short.duration + 2. * long.step);
    }
    let first = (low.max(0.) / step).floor() as usize;
    let end = (high.min(long.duration) / step).ceil() as usize;
    if end <= first || (end - first) as f64 * step >= long.duration * 0.7 {
        return Ok(None);
    }
    Ok(Some((
        first_short,
        crate::video_decode::Window {
            first,
            end,
            duration: long.duration,
        },
    )))
}

// Cap each cell's error so a subtitle or a corner watermark cannot dominate.
// Centred luminance measures structure, absolute luminance and chroma reject
// unrelated scenes with a similar outline.
fn similarity(a: &Grid, b: &Grid) -> f32 {
    let bias = a.mean - b.mean;
    let (shape, bright, color) = channel_errors(a, b, bias);
    let error = (0.84 * shape as f32 + 0.57 * bright as f32) / 64.
        + 0.49 * color as f32 / 32.
        + 0.12 * bias.abs() as f32;
    (100. - error).max(0.)
}

fn frame_score(a: &Frame, b: &Frame) -> f32 {
    let mut score = similarity(&a.views[0], &b.views[0]);
    if score < 98.5 {
        for s in 1..SCALES {
            let penalty = 0.45 * s as f32;
            score = score
                .max(similarity(&a.views[s], &b.views[0]) - penalty)
                .max(similarity(&a.views[0], &b.views[s]) - penalty);
        }
    }
    score
}

#[derive(Clone, Copy)]
struct Anchor {
    a: usize,
    b: usize,
    score: f32,
}

// Probe a bounded number of postings for each hash band. The actual RGB
// descriptors must agree before a hash collision gets a vote.
fn anchors(
    a: &Signature,
    b: &Signature,
    floor: f32,
    control: &Control,
) -> Result<Vec<Anchor>, String> {
    let mut out = Vec::new();
    let mut candidates = Vec::<usize>::new();
    let mut best = Vec::<Anchor>::new();
    for (i, frame) in a.frames.iter().enumerate() {
        if i % 64 == 0 {
            control.check()?;
        }
        if !frame.anchor {
            continue;
        }
        candidates.clear();
        for (scale, v) in frame.views.iter().enumerate() {
            for n in 0..BANDS {
                let key = band(v.bits, n);
                let postings = b.index.lookup(key);
                let len = postings.len();
                if len == 0 {
                    continue;
                }
                // Spread samples across long, repetitive postings.
                let stride = len.div_ceil(MAX_BUCKET);
                for &posting in postings.iter().step_by(stride) {
                    let id = posting as u32 as usize;
                    let j = id / SCALES;
                    let other_scale = id % SCALES;
                    if scale != 0 && other_scale != 0 {
                        continue;
                    }
                    let other = &b.frames[j].views[other_scale];
                    if (v.bits ^ other.bits).count_ones() <= 19
                        && (v.mean - other.mean).abs() <= 32
                        && (v.contrast - other.contrast).abs() <= 21
                    {
                        candidates.push(j);
                    }
                }
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        best.clear();
        for &j in &candidates {
            let score = frame_score(frame, &b.frames[j]);
            if score >= floor {
                best.push(Anchor { a: i, b: j, score });
            }
        }
        best.sort_unstable_by(|x, y| y.score.total_cmp(&x.score).then_with(|| x.b.cmp(&y.b)));
        out.extend(best.iter().take(MAX_ANCHORS).copied());
    }
    Ok(out)
}

#[derive(Clone, Copy)]
struct Limits {
    score: f32,
    seconds: f64,
    coverage: f64,
    full: f64,
}

impl Limits {
    // A is the shorter video throughout the search.
    fn classify(self, a: &Signature, b: &Signature, len_a: f64, len_b: f64) -> Option<bool> {
        if len_a <= 0. || len_b <= 0. {
            return None;
        }
        let ca = 100. * len_a / a.duration;
        let cb = 100. * len_b / b.duration;
        if ca.min(cb) + 1e-6 >= self.full {
            Some(true)
        } else if len_a.min(len_b) + 1e-6 >= self.seconds && ca + 1e-6 >= self.coverage {
            Some(false)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy)]
struct Line {
    // t_b = rate * t_a + offset
    rate: f64,
    offset: f64,
    weight: f64,
}

impl Line {
    fn bounds(self, a: &Signature, b: &Signature) -> (f64, f64) {
        (
            (-self.offset / self.rate).max(0.),
            ((b.duration - self.offset) / self.rate).min(a.duration),
        )
    }
}

#[derive(Default)]
struct Vote {
    weight: f64,
    moment: f64,
    count: usize,
    last_frame: usize,
}

fn hypotheses(
    a: &Signature,
    b: &Signature,
    pairs: &[Anchor],
    limits: Limits,
    allow_speed: bool,
    control: &Control,
) -> Result<Vec<Line>, String> {
    let mut rates: Vec<f64> = vec![1.0];
    if allow_speed {
        for factor in [
            1.05,
            1.1,
            1.2,
            1.25,
            4. / 3.,
            1.5,
            1.75,
            2.,
            25. / 24.,
            1. / 0.9,
            1. / 0.95,
        ] {
            rates.extend([factor, 1. / factor]);
        }
        let ratio = b.duration / a.duration;
        if ratio <= 2. && rates.iter().all(|r| (r - ratio).abs() > 0.0001) {
            rates.push(ratio);
        }
    }
    let mut pool = Vec::<Line>::new();
    let mut votes = HashMap::<i64, Vote>::new();
    for rate in rates {
        control.check()?;
        votes.clear();
        let bin = (a.step * rate).max(b.step);
        for (n, pair) in pairs.iter().enumerate() {
            if n % 4096 == 0 {
                control.check()?;
            }
            let offset = b.frames[pair.b].time - a.frames[pair.a].time * rate;
            let key = (offset / bin).round() as i64;
            let vote = votes.entry(key).or_default();
            // A run of indistinguishable frames may only vote once per source sample.
            if vote.count != 0 && vote.last_frame == pair.a {
                continue;
            }
            let weight = f64::from((pair.score - 65.).max(1.)).powi(2);
            vote.weight += weight;
            vote.moment += weight * offset;
            vote.last_frame = pair.a;
            vote.count += 1;
        }
        let mut local = Vec::new();
        for vote in votes.values() {
            if vote.count < 2 && a.frames.len() > 4 {
                continue;
            }
            let mut offset = vote.moment / vote.weight;
            if offset.abs() < 0.15 * bin {
                offset = 0.;
            }
            let tail = b.duration - a.duration * rate;
            if offset != 0. && (offset - tail).abs() < 0.1 * bin {
                offset = tail;
            }
            let line = Line {
                rate,
                offset,
                weight: vote.weight,
            };
            let (start, end) = line.bounds(a, b);
            if limits
                .classify(a, b, end - start, (end - start) * rate)
                .is_some()
            {
                local.push(line);
            }
        }
        local.sort_unstable_by(|x, y| {
            y.weight
                .total_cmp(&x.weight)
                .then_with(|| x.offset.total_cmp(&y.offset))
        });
        pool.extend(local.into_iter().take(12));
    }
    pool.sort_by(|x, y| y.weight.total_cmp(&x.weight));
    // Direct alignment also covers clips too short to supply multiple anchors.
    let mut lines = vec![Line {
        rate: 1.,
        offset: 0.,
        weight: 0.,
    }];
    if allow_speed && b.duration / a.duration <= 2. && a.frames.len() <= 8 {
        lines.push(Line {
            rate: b.duration / a.duration,
            offset: 0.,
            weight: 0.,
        });
    }
    for line in pool {
        if lines.iter().any(|other| {
            (other.offset - line.offset).abs() < b.step * 0.45
                && ((other.rate - line.rate) * a.duration).abs() < b.step * 0.45
        }) {
            continue;
        }
        lines.push(line);
        if lines.len() >= MAX_LINES {
            break;
        }
    }
    Ok(lines)
}

#[derive(Clone, Copy)]
struct Match {
    a: usize,
    b: usize,
    score: f32,
}

// Locate a sampled frame on either side of the predicted time. Keep the
// tolerance narrower than one sample so the path cannot follow arbitrary cuts.
fn point(a: &Frame, b: &Signature, predicted: f64, min_b: usize) -> Option<(usize, f32)> {
    let upper = b.frames.partition_point(|f| f.time < predicted);
    let mut found: Option<(usize, f32)> = None;
    for j in upper.saturating_sub(1)..=(upper.min(b.frames.len() - 1)) {
        let f = &b.frames[j];
        if j < min_b || !f.useful || (f.time - predicted).abs() > b.step * 0.82 {
            continue;
        }
        let score = frame_score(a, f);
        if found.is_none_or(|(_, s)| score > s) {
            found = Some((j, score));
        }
    }
    found
}

fn segment(
    a: &Signature,
    b: &Signature,
    line: Line,
    hits: &[Match],
    limits: Limits,
    control: &Control,
) -> Result<Option<Hit>, String> {
    let (Some(first), Some(last)) = (hits.first(), hits.last()) else {
        return Ok(None);
    };
    let (low, high) = line.bounds(a, b);
    let mut start = a.frames[first.a].time.max(low);
    let mut end = (a.frames[last.a].time + a.step).min(high);
    // Absorb at most one uninformative boundary sample. A long black lead-in
    // never increases the amount of time credited to a matching scene.
    if start - low <= a.step * 1.01
        && (start - low < a.step * 0.2 || first.a > 0 && !a.frames[first.a - 1].useful)
    {
        start = low;
    }
    if high - end <= a.step * 1.01
        && (high - end < a.step * 0.2 || a.frames.get(last.a + 1).is_some_and(|f| !f.useful))
    {
        end = high;
    }
    let b_start = (start * line.rate + line.offset).clamp(0., b.duration);
    let b_end = (end * line.rate + line.offset).clamp(0., b.duration);
    let len_a = end - start;
    let len_b = b_end - b_start;
    let Some(full) = limits.classify(a, b, len_a, len_b) else {
        return Ok(None);
    };
    let tiny = full && a.frames.len() <= 4 && b.frames.len() <= 8;
    // Ignore a short common opening occupying only a small part of both works.
    if !full
        && start <= a.step
        && b_start <= b.step
        && len_a <= 25.
        && len_a < 0.25 * a.duration
        && len_b < 0.25 * b.duration
    {
        return Ok(None);
    }
    if hits.len() < 3 && !tiny {
        return Ok(None);
    }
    let mut usable = 0usize;
    for (k, f) in a.frames[first.a..=last.a].iter().enumerate() {
        if k % 1024 == 0 {
            control.check()?;
        }
        usable += f.useful as usize;
    }
    let density = hits.len() as f32 / usable.max(1) as f32;
    if density < 0.65 || hits.len() * 2 < last.a - first.a + 1 {
        return Ok(None);
    }

    let mut support = [0usize; 3];
    let mut changes = 0;
    let mut moving = [false; 3];
    let mut previous = *first;
    let mut total = 0f64;
    for (k, p) in hits.iter().enumerate() {
        if k % 1024 == 0 {
            control.check()?;
        }
        let t = a.frames[p.a].time;
        let third = (3. * (t - start) / len_a).floor() as usize;
        support[third.min(2)] += 1;
        total += f64::from(p.score);
        if changed(&a.frames[previous.a].views[0], &a.frames[p.a].views[0])
            && changed(&b.frames[previous.b].views[0], &b.frames[p.b].views[0])
        {
            changes += 1;
            moving[third.min(2)] = true;
            previous = *p;
        }
    }
    let spread = support.iter().all(|&n| n > 0);
    if !tiny
        && (!spread && last.a - first.a >= 5
            || changes < 1
            || changes < 2 && last.a - first.a >= 6
            || len_a >= 12. && moving.iter().filter(|&&v| v).count() < 2)
    {
        return Ok(None);
    }
    let score = (total / hits.len() as f64) as f32 * (0.82 + 0.18 * density);
    if score + 1e-4 < limits.score || (tiny && changes == 0 && score < 96.) {
        return Ok(None);
    }
    let basis = if hits.len() == 1 {
        "僅一個有效取樣畫面，無法判斷動態"
    } else if changes == 0 {
        "短片畫面高度相近，動態證據有限"
    } else if spread {
        "前、中、後段的明暗輪廓與色彩皆吻合"
    } else {
        "連續取樣的畫面輪廓、色彩與變化吻合"
    };
    let mut reason = format!(
        "{basis}，{}／{usable} 個有效取樣吻合，涵蓋短片 {:.1}%",
        hits.len(),
        100. * len_a / a.duration
    );
    if (line.rate - 1.).abs() > 0.001 {
        reason.push_str(&format!(
            "，兩段時長比約 {:.3} 倍",
            line.rate.max(1. / line.rate)
        ));
    }
    Ok(Some(Hit {
        percent: score.clamp(0., 100.),
        a_start: start,
        a_end: end,
        b_start,
        b_end,
        a_duration: a.duration,
        b_duration: b.duration,
        full,
        reason,
    }))
}

fn trace(
    a: &Signature,
    b: &Signature,
    line: Line,
    limits: Limits,
    floor: f32,
    control: &Control,
    out: &mut Vec<Hit>,
) -> Result<(), String> {
    let (low, high) = line.bounds(a, b);
    if limits
        .classify(a, b, high - low, (high - low) * line.rate)
        .is_none()
    {
        return Ok(());
    }
    let mut run = Vec::<Match>::new();
    let mut min_b = 0;
    let mut missed = 0usize;
    let first = a.frames.partition_point(|f| f.time + 1e-6 < low);
    let mut prior_predicted = None::<f64>;
    for (i, f) in a.frames.iter().enumerate().skip(first) {
        if i % 64 == 0 {
            control.check()?;
        }
        if f.time >= high - 1e-7 {
            break;
        }
        let predicted = f.time * line.rate + line.offset;
        let p = if f.useful {
            point(f, b, predicted, min_b)
        } else {
            None
        };
        if let Some((j, score)) = p.filter(|&(_, s)| s >= floor) {
            // When comparing a slower timeline against a faster one, a
            // target sample may legitimately correspond to two source frames.
            min_b = j;
            prior_predicted = Some(predicted);
            run.push(Match { a: i, b: j, score });
            missed = 0;
        } else if !run.is_empty() {
            if f.useful {
                missed += 1;
            }
            let gap = (predicted - prior_predicted.unwrap_or(predicted)) / line.rate;
            if missed >= 3 || gap >= 6.0_f64.max(3. * a.step) {
                if let Some(hit) = segment(a, b, line, &run, limits, control)? {
                    out.push(hit);
                }
                run.clear();
                missed = 0;
            }
        }
    }
    if let Some(hit) = segment(a, b, line, &run, limits, control)? {
        out.push(hit);
    }
    Ok(())
}

fn same_interval(x0: f64, x1: f64, y0: f64, y1: f64) -> bool {
    x1.min(y1) - x0.max(y0) >= 0.65 * (x1 - x0).min(y1 - y0)
}

fn rank(h: &Hit) -> f64 {
    (h.a_end - h.a_start).min(h.b_end - h.b_start) * f64::from(h.percent).powi(2)
}

pub fn compare(
    a: &Signature,
    b: &Signature,
    min_percent: f32,
    min_seconds: f64,
    min_coverage: f32,
    full_coverage: f32,
    allow_speed: bool,
    control: &Control,
) -> Result<Vec<Hit>, String> {
    control.check()?;
    if !min_seconds.is_finite()
        || min_seconds < 0.
        || [min_percent, min_coverage, full_coverage]
            .iter()
            .any(|v| !(0.0..=100.0).contains(v))
    {
        return Err("影片比對門檻無效，請使用 0 至 100 的百分比及非負秒數".into());
    }
    let reversed = a.duration > b.duration;
    let (a, b) = if reversed { (b, a) } else { (a, b) };
    if a.index.is_empty() || b.index.is_empty() {
        return Ok(Vec::new());
    }
    let limits = Limits {
        score: min_percent,
        seconds: min_seconds,
        coverage: f64::from(min_coverage),
        full: f64::from(full_coverage),
    };
    // Bound work by sparse anchor votes and a fixed number of one-dimensional
    // tracks, never a matrix of every possible pair of frames.
    let floor = (min_percent - 15.).clamp(62., 86.);
    let pairs = anchors(a, b, floor.max(70.), control)?;
    let lines = hypotheses(a, b, &pairs, limits, allow_speed, control)?;
    let mut candidates = Vec::new();
    for line in lines {
        control.check()?;
        trace(a, b, line, limits, floor, control, &mut candidates)?;
    }
    // Suppress alternate speeds/offsets describing the same two intervals.
    // If only one interval overlaps, the second occurrence is retained.
    candidates.sort_by(|x, y| {
        y.full
            .cmp(&x.full)
            .then_with(|| rank(y).total_cmp(&rank(x)))
    });
    let mut unique = Vec::<Hit>::new();
    for (i, h) in candidates.into_iter().enumerate() {
        if i % 64 == 0 {
            control.check()?;
        }
        if unique.iter().any(|v| {
            same_interval(h.a_start, h.a_end, v.a_start, v.a_end)
                && same_interval(h.b_start, h.b_end, v.b_start, v.b_end)
        }) {
            continue;
        }
        unique.push(h);
        if unique.len() == 64 {
            break;
        }
    }
    if reversed {
        for h in &mut unique {
            std::mem::swap(&mut h.a_start, &mut h.b_start);
            std::mem::swap(&mut h.a_end, &mut h.b_end);
            std::mem::swap(&mut h.a_duration, &mut h.b_duration);
        }
    }
    unique.sort_by(|x, y| {
        x.a_start
            .total_cmp(&y.a_start)
            .then_with(|| x.b_start.total_cmp(&y.b_start))
    });
    Ok(unique)
}

fn add_frame(
    frames: &mut Vec<Frame>,
    index: &mut Vec<u64>,
    previous: &mut Option<usize>,
    time: f64,
    views: [Grid; SCALES],
) {
    let base = &views[0];
    let useful = base.contrast >= 4 && (6..=249).contains(&base.mean);
    let anchor = useful
        && (*previous).is_none_or(|i| {
            let prev = &frames[i];
            time - prev.time >= 8. || changed(base, &prev.views[0])
        });
    let i = frames.len();
    if anchor {
        *previous = Some(i);
        for (scale, v) in views.iter().enumerate() {
            let id = (i * SCALES + scale) as u64;
            for n in 0..BANDS {
                index.push(band(v.bits, n) | id);
            }
        }
    }
    frames.push(Frame {
        time,
        views,
        useful,
        anchor,
    });
}

#[cfg(not(target_arch = "x86_64"))]
fn channel_errors(a: &Grid, b: &Grid, bias: i16) -> (i32, i32, i32) {
    let mut shape = 0i32;
    let mut bright = 0i32;
    for (&p, &q) in a.y.iter().zip(&b.y) {
        let d = i16::from(p) - i16::from(q);
        shape += (d - bias).abs().min(44) as i32;
        bright += d.abs().min(52) as i32;
    }
    let color: i32 = a
        .chroma
        .iter()
        .zip(&b.chroma)
        .map(|(&p, &q)| i32::from(p.abs_diff(q).min(38)))
        .sum();
    (shape, bright, color)
}

// Persist the timeline and quantized Y/chroma only. Hash bands, summary
// statistics, anchor flags and posting lists can all be rebuilt from these.
const CACHE_FRAME_BYTES: usize = 8 + SCALES * 96;

pub fn pack(sig: &Signature) -> Vec<u8> {
    let mut out = Vec::with_capacity(28 + sig.frames.len() * CACHE_FRAME_BYTES);
    out.extend_from_slice(b"AFV1");
    out.extend_from_slice(&sig.duration.to_le_bytes());
    out.extend_from_slice(&sig.step.to_le_bytes());
    out.extend_from_slice(&(sig.frames.len() as u32).to_le_bytes());
    for f in &sig.frames {
        out.extend_from_slice(&f.time.to_le_bytes());
        for view in &f.views {
            out.extend_from_slice(&view.y);
            out.extend_from_slice(&view.chroma.map(|v| v as u8));
        }
    }
    let checksum = crc32fast::hash(&out);
    out.extend_from_slice(&checksum.to_le_bytes());
    out
}

pub fn unpack(bytes: &[u8]) -> Option<Signature> {
    if bytes.len() < 28 || !bytes.starts_with(b"AFV1") {
        return None;
    }
    let duration = f64::from_le_bytes(bytes[4..12].try_into().ok()?);
    let step = f64::from_le_bytes(bytes[12..20].try_into().ok()?);
    let count = u32::from_le_bytes(bytes[20..24].try_into().ok()?) as usize;
    if !(1..=24_000).contains(&count)
        || bytes.len() != 28 + count * CACHE_FRAME_BYTES
        || !step.is_finite()
        || step <= 0.
        || step > 86_400.
        || !duration.is_finite()
        || duration <= 0.
        || duration > 2_073_600_001.
    {
        return None;
    }
    let (payload, tail) = bytes.split_at(bytes.len() - 4);
    if crc32fast::hash(payload) != u32::from_le_bytes(tail.try_into().ok()?) {
        return None;
    }
    let mut frames = Vec::<Frame>::with_capacity(count);
    let mut index = Vec::new();
    let mut previous = None;
    for raw in payload[24..].chunks_exact(CACHE_FRAME_BYTES) {
        let time = f64::from_le_bytes(raw[..8].try_into().ok()?);
        if !time.is_finite()
            || time < 0.
            || time >= duration
            || frames.last().is_some_and(|f| f.time >= time)
        {
            return None;
        }
        let views = std::array::from_fn(|i| {
            let offset = 8 + i * 96;
            let mut y = [0; 64];
            let mut uv = [0u8; 32];
            y.copy_from_slice(&raw[offset..offset + 64]);
            uv.copy_from_slice(&raw[offset + 64..offset + 96]);
            grid_from_channels(y, uv.map(|v| v as i8))
        });
        add_frame(&mut frames, &mut index, &mut previous, time, views);
    }
    Some(Signature {
        duration,
        step,
        frames,
        index: BandIndex::new(index),
    })
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn channel_errors(a: &Grid, b: &Grid, bias: i16) -> (i32, i32, i32) {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86-64. Loads are unaligned but stay within
    // their arrays. Eight capped error terms per lane fit in signed 16 bits.
    unsafe {
        let z = _mm_setzero_si128();
        let center = _mm_set1_epi16(bias);
        let mut shape = z;
        let mut bright = z;
        for i in (0..64).step_by(16) {
            let p = _mm_loadu_si128(a.y.as_ptr().add(i).cast());
            let q = _mm_loadu_si128(b.y.as_ptr().add(i).cast());
            for d in [
                _mm_sub_epi16(_mm_unpacklo_epi8(p, z), _mm_unpacklo_epi8(q, z)),
                _mm_sub_epi16(_mm_unpackhi_epi8(p, z), _mm_unpackhi_epi8(q, z)),
            ] {
                let s = _mm_sub_epi16(d, center);
                let ds = _mm_max_epi16(s, _mm_sub_epi16(z, s));
                let db = _mm_max_epi16(d, _mm_sub_epi16(z, d));
                shape = _mm_add_epi16(shape, _mm_min_epi16(ds, _mm_set1_epi16(44)));
                bright = _mm_add_epi16(bright, _mm_min_epi16(db, _mm_set1_epi16(52)));
            }
        }
        let mut rgb = z;
        let sign = _mm_set1_epi8(-128);
        for i in [0, 16] {
            let p = _mm_xor_si128(_mm_loadu_si128(a.chroma.as_ptr().add(i).cast()), sign);
            let q = _mm_xor_si128(_mm_loadu_si128(b.chroma.as_ptr().add(i).cast()), sign);
            let delta = _mm_or_si128(_mm_subs_epu8(p, q), _mm_subs_epu8(q, p));
            rgb = _mm_add_epi64(rgb, _mm_sad_epu8(_mm_min_epu8(delta, _mm_set1_epi8(38)), z));
        }
        let s: [i32; 4] = std::mem::transmute(_mm_madd_epi16(shape, _mm_set1_epi16(1)));
        let b: [i32; 4] = std::mem::transmute(_mm_madd_epi16(bright, _mm_set1_epi16(1)));
        let c: [i64; 2] = std::mem::transmute(rgb);
        (
            s.into_iter().sum(),
            b.into_iter().sum(),
            (c[0] + c[1]) as i32,
        )
    }
}

mod index;
pub use index::SearchIndex;
