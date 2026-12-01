// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Crop-tolerant second cover fingerprint using border trimming and a
//! multi-window 2D-DCT perceptual hash (`cover_crop_hash`).

use std::sync::OnceLock;

use image::DynamicImage;

use super::{Opened, orient_luma, to_luma};

/// Minimum width and height (pixels) required for crop-tolerant matching.
pub const MIN_CROP_EDGE: u32 = 16;

/// Number of 64-bit hashes packed in `cover_crop_hash`: untrimmed full,
/// trimmed full, and 28 canonical crop windows.
pub const CROP_WINDOW_COUNT: usize = 30;
pub const CROP_HASH_HEX_LEN: usize = CROP_WINDOW_COUNT * 16;

/// Maximum Hamming distance for matching a 63-bit AC pHash window.
pub const CROP_HASH_DISTANCE: u32 = 6;

type WindowSpec = (usize, usize, usize, usize);

const WINDOWS: [WindowSpec; 28] = [
    // 5 at 75% (centre + 4 corners)
    (125, 125, 750, 750),
    (0, 0, 750, 750),
    (250, 0, 750, 750),
    (0, 250, 750, 750),
    (250, 250, 750, 750),
    // 4x4 grid at 55% + centre 55%
    (225, 225, 550, 550),
    (0, 0, 550, 550),
    (150, 0, 550, 550),
    (300, 0, 550, 550),
    (450, 0, 550, 550),
    (0, 150, 550, 550),
    (150, 150, 550, 550),
    (300, 150, 550, 550),
    (450, 150, 550, 550),
    (0, 300, 550, 550),
    (150, 300, 550, 550),
    (300, 300, 550, 550),
    (450, 300, 550, 550),
    (0, 450, 550, 550),
    (150, 450, 550, 550),
    (300, 450, 550, 550),
    (450, 450, 550, 550),
    // 6 aspect bands at 75%
    (0, 0, 1000, 750),
    (0, 125, 1000, 750),
    (0, 250, 1000, 750),
    (0, 0, 750, 1000),
    (125, 0, 750, 1000),
    (250, 0, 750, 1000),
];

/// Query-side inset windows to bridge arbitrary crop scales (60%..90%)
/// against the cover's 55% and 75% grids without extra stored hashes.
const BRIDGE_WINDOWS: [WindowSpec; 11] = [
    (0, 0, 800, 800),
    (200, 0, 800, 800),
    (0, 200, 800, 800),
    (200, 200, 800, 800),
    (100, 100, 800, 800),
    (75, 75, 850, 850),
    (0, 0, 850, 850),
    (150, 150, 850, 850),
    (75, 0, 850, 850),
    (0, 75, 850, 850),
    (40, 40, 920, 920),
];

/// Precomputed crop-tolerant fingerprint for a query image.
pub struct CropFingerprint {
    pub image_hash: String,
    pub crop_hash: String,
    pub full_dhash: Option<u64>,
    pub trimmed_dhash: Option<u64>,
    pub query_windows: Vec<u64>,
    pub query_bridge: Vec<u64>,
}

/// Returns `Some(bits)` when a 64-bit hash carries layout information (neither
/// all-zero nor all-one).
pub fn layout_hash_u64(bits: u64) -> Option<u64> {
    (bits != 0 && bits != u64::MAX).then_some(bits)
}

/// Parses 16 lower-case hex digits into a non-uniform 64-bit hash.
pub fn layout_hash(hash: &str) -> Option<u64> {
    let digits = hash.len() == 16 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let bits = u64::from_str_radix(hash, 16).ok().filter(|_| digits)?;
    layout_hash_u64(bits)
}

/// Parses a stored `cover_crop_hash` string into 30 optional layout hashes.
/// Returns `None` if malformed or if every window is uniform.
pub fn parse_crop_hashes(raw: &str) -> Option<Vec<Option<u64>>> {
    if raw.len() != CROP_HASH_HEX_LEN
        || !raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    let out: Vec<Option<u64>> = (0..CROP_WINDOW_COUNT)
        .map(|i| layout_hash(&raw[i * 16..(i + 1) * 16]))
        .collect();
    out.iter().any(Option::is_some).then_some(out)
}

pub(crate) fn luma_buffer(opened: &Opened, image: &DynamicImage) -> (usize, usize, Vec<u8>) {
    let (w, h, luma) = to_luma(image);
    let (w, h, luma) = orient_luma(w, h, luma, opened.orientation);
    (w as usize, h as usize, luma)
}

fn axis_mean<I: Iterator<Item = u8>>(pixels: I, len: usize) -> i32 {
    let sum: i32 = pixels.map(i32::from).sum();
    let count = len as i32;
    (sum + count / 2) / count
}

fn axis_flat<I: Iterator<Item = u8>>(pixels: I, len: usize, ref_mean: i32) -> bool {
    let (mut min_v, mut max_v, mut sum) = (u8::MAX, 0u8, 0i32);
    for p in pixels {
        min_v = min_v.min(p);
        max_v = max_v.max(p);
        sum += i32::from(p);
    }
    let count = len as i32;
    let mean = (sum + count / 2) / count;
    i32::from(max_v - min_v) <= 8 && (mean - ref_mean).abs() <= 8
}

fn has_contrast(w: usize, luma: &[u8], x0: usize, y0: usize, x1: usize, y1: usize) -> bool {
    let (mut min_v, mut max_v) = (u8::MAX, 0u8);
    for y in y0..y1 {
        for &p in &luma[y * w + x0..y * w + x1] {
            min_v = min_v.min(p);
            max_v = max_v.max(p);
            if max_v - min_v > 12 {
                return true;
            }
        }
    }
    false
}

/// Trim flat uniform outer borders on paired opposing edges (letterbox bars,
/// pillarbox bars, frames), keeping at least one-third of each axis (and at
/// least `MIN_CROP_EDGE`) and reverting if trimming leaves a flat box.
pub(crate) fn trim_borders(w: usize, h: usize, luma: &[u8]) -> (usize, usize, usize, usize) {
    let min_w = (w / 3).max(MIN_CROP_EDGE as usize);
    let min_h = (h / 3).max(MIN_CROP_EDGE as usize);
    if w <= min_w && h <= min_h {
        return (0, 0, w, h);
    }
    let (mut x0, mut x1) = (0usize, w);
    let (mut y0, mut y1) = (0usize, h);

    let row = |y, a, b| luma[y * w + a..y * w + b].iter().copied();
    let top_ref = axis_mean(row(0, x0, x1), x1 - x0);
    let mut ty0 = 0usize;
    while y1 - ty0 > min_h && axis_flat(row(ty0, x0, x1), x1 - x0, top_ref) {
        ty0 += 1;
    }
    let bot_ref = axis_mean(row(h - 1, x0, x1), x1 - x0);
    let mut ty1 = h;
    while ty1 - ty0 > min_h && axis_flat(row(ty1 - 1, x0, x1), x1 - x0, bot_ref) {
        ty1 -= 1;
    }
    if ty0 > 0 && ty1 < h {
        y0 = ty0;
        y1 = ty1;
    }

    let col = |x, a, b| (a..b).map(move |y| luma[y * w + x]);
    let left_ref = axis_mean(col(0, y0, y1), y1 - y0);
    let mut tx0 = 0usize;
    while x1 - tx0 > min_w && axis_flat(col(tx0, y0, y1), y1 - y0, left_ref) {
        tx0 += 1;
    }
    let right_ref = axis_mean(col(w - 1, y0, y1), y1 - y0);
    let mut tx1 = w;
    while tx1 - tx0 > min_w && axis_flat(col(tx1 - 1, y0, y1), y1 - y0, right_ref) {
        tx1 -= 1;
    }
    if tx0 > 0 && tx1 < w {
        x0 = tx0;
        x1 = tx1;
    }

    if !has_contrast(w, luma, x0, y0, x1, y1) {
        return (0, 0, w, h);
    }
    (x0, y0, x1 - x0, y1 - y0)
}

/// Summed-area table over an 8-bit luma buffer for O(1) sub-window area means.
struct Sat {
    stride: usize,
    data: Vec<u64>,
}

impl Sat {
    fn new(w: usize, h: usize, luma: &[u8]) -> Self {
        let stride = w + 1;
        let mut data = vec![0u64; stride * (h + 1)];
        for y in 0..h {
            let mut row_sum = 0u64;
            let src = &luma[y * w..(y + 1) * w];
            let prev = y * stride;
            let curr = (y + 1) * stride;
            for x in 0..w {
                row_sum += u64::from(src[x]);
                data[curr + x + 1] = data[prev + x + 1] + row_sum;
            }
        }
        Self { stride, data }
    }

    fn downsample_32x32(&self, x0: usize, y0: usize, cw: usize, ch: usize) -> [f64; 32 * 32] {
        let mut out = [0.0f64; 32 * 32];
        for gy in 0..32 {
            let sy0 = y0 + (gy * ch) / 32;
            let sy1 = (y0 + ((gy + 1) * ch) / 32).max(sy0 + 1);
            let r0 = sy0 * self.stride;
            let r1 = sy1 * self.stride;
            for gx in 0..32 {
                let sx0 = x0 + (gx * cw) / 32;
                let sx1 = (x0 + ((gx + 1) * cw) / 32).max(sx0 + 1);
                let sum = self.data[r1 + sx1] + self.data[r0 + sx0]
                    - self.data[r0 + sx1]
                    - self.data[r1 + sx0];
                let area = ((sx1 - sx0) * (sy1 - sy0)) as f64;
                out[gy * 32 + gx] = sum as f64 / area;
            }
        }
        out
    }
}

fn dct_cos_table() -> &'static [[f64; 32]; 8] {
    static TABLE: OnceLock<[[f64; 32]; 8]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [[0.0f64; 32]; 8];
        for (u, row) in table.iter_mut().enumerate() {
            for (x, cell) in row.iter_mut().enumerate() {
                *cell = (std::f64::consts::PI * (x as f64 + 0.5) * (u as f64) / 32.0).cos();
            }
        }
        table
    })
}

fn phash_sat(sat: &Sat, x0: usize, y0: usize, cw: usize, ch: usize) -> u64 {
    let grid = sat.downsample_32x32(x0, y0, cw, ch);
    let (mut min_v, mut max_v) = (f64::INFINITY, f64::NEG_INFINITY);
    for &g in &grid {
        min_v = min_v.min(g);
        max_v = max_v.max(g);
    }
    if max_v - min_v <= 2.0 {
        return 0;
    }
    let cos = dct_cos_table();
    let mut row_dct = [0.0f64; 32 * 8];
    for (y, row) in grid.as_chunks::<32>().0.iter().enumerate() {
        for (u, cu) in cos.iter().enumerate() {
            row_dct[y * 8 + u] = row.iter().zip(cu).map(|(&g, &c)| g * c).sum();
        }
    }
    let mut ac = [0.0f64; 63];
    let mut idx = 0usize;
    for (v, cv) in cos.iter().enumerate() {
        for u in 0..8 {
            if u == 0 && v == 0 {
                continue;
            }
            ac[idx] = (0..32).map(|y| row_dct[y * 8 + u] * cv[y]).sum();
            idx += 1;
        }
    }
    let mut sorted = ac;
    sorted.sort_by(f64::total_cmp);
    let median = sorted[31];
    let mut bits: u64 = 0;
    for value in ac {
        bits = (bits << 1) | u64::from(value > median);
    }
    bits
}

struct WindowFrame {
    sat: Sat,
    w: usize,
    h: usize,
    bounds: WindowSpec,
}

impl WindowFrame {
    fn new(w: usize, h: usize, luma: &[u8]) -> Self {
        Self {
            sat: Sat::new(w, h, luma),
            w,
            h,
            bounds: trim_borders(w, h, luma),
        }
    }
}

fn map_windows(frame: &WindowFrame, specs: &[WindowSpec]) -> Vec<u64> {
    let (bx, by, bw, bh) = frame.bounds;
    specs
        .iter()
        .map(|&(xp, yp, wp, hp)| {
            let x0 = bx + (bw * xp) / 1000;
            let y0 = by + (bh * yp) / 1000;
            let cw = ((bw * wp) / 1000).max(1).min(frame.w - x0);
            let ch = ((bh * hp) / 1000).max(1).min(frame.h - y0);
            phash_sat(&frame.sat, x0, y0, cw, ch)
        })
        .collect()
}

fn window_hashes(frame: &WindowFrame) -> Vec<u64> {
    let (bx, by, bw, bh) = frame.bounds;
    let mut out = Vec::with_capacity(CROP_WINDOW_COUNT);
    out.push(phash_sat(&frame.sat, 0, 0, frame.w, frame.h));
    out.push(phash_sat(&frame.sat, bx, by, bw, bh));
    out.extend(map_windows(frame, &WINDOWS));
    out
}

fn format_hashes(hashes: &[u64]) -> String {
    let mut s = String::with_capacity(hashes.len() * 16);
    for h in hashes {
        use std::fmt::Write;
        let _ = write!(s, "{h:016x}");
    }
    s
}

/// Crop-tolerant second hash for `cover_facts`. Empty if smaller than
/// `MIN_CROP_EDGE` or uniform across every window.
pub(crate) fn crop_hash_luma(w: usize, h: usize, luma: &[u8]) -> String {
    if w < MIN_CROP_EDGE as usize || h < MIN_CROP_EDGE as usize {
        return String::new();
    }
    let frame = WindowFrame::new(w, h, luma);
    let hashes = window_hashes(&frame);
    if !hashes.iter().any(|&h| layout_hash_u64(h).is_some()) {
        return String::new();
    }
    format_hashes(&hashes)
}

/// Full query fingerprint for `lamp find-photo --crop-tolerant`.
pub(crate) fn fingerprint_luma(
    w: usize,
    h: usize,
    luma: &[u8],
    full_dhash: String,
    trimmed_dhash: Option<String>,
) -> std::result::Result<CropFingerprint, String> {
    let frame = WindowFrame::new(w, h, luma);
    let query_windows = window_hashes(&frame);
    let query_bridge = map_windows(&frame, &BRIDGE_WINDOWS);
    let full_dhash_bits = layout_hash(&full_dhash);
    let trimmed_dhash_bits = trimmed_dhash
        .as_deref()
        .and_then(layout_hash)
        .or(full_dhash_bits);
    let has_layout = full_dhash_bits.is_some()
        || trimmed_dhash_bits.is_some()
        || query_windows.iter().any(|&h| layout_hash_u64(h).is_some());
    if !has_layout {
        return Err("it is a blank or single-colour picture".into());
    }
    Ok(CropFingerprint {
        image_hash: full_dhash,
        crop_hash: format_hashes(&query_windows),
        full_dhash: full_dhash_bits,
        trimmed_dhash: trimmed_dhash_bits,
        query_windows,
        query_bridge,
    })
}

fn check_pair(a: Option<u64>, b: Option<u64>, limit: u32, best: &mut Option<u32>) {
    if let (Some(a), Some(b)) = (a, b) {
        let d = (a ^ b).count_ones();
        if d <= limit {
            *best = Some(best.map_or(d, |cur| cur.min(d)));
        }
    }
}

/// Minimum matched Hamming distance between a query and an album's `cover_hash`
/// (within `dhash_limit`) and `cover_crop_hash` (within `CROP_HASH_DISTANCE`).
pub fn min_crop_distance(
    fp: &CropFingerprint,
    cover_dhash: Option<u64>,
    cover_crop: Option<&[Option<u64>]>,
    dhash_limit: u32,
) -> Option<u32> {
    let mut best: Option<u32> = None;
    check_pair(fp.full_dhash, cover_dhash, dhash_limit, &mut best);
    check_pair(fp.trimmed_dhash, cover_dhash, dhash_limit, &mut best);
    let Some(c_wins) = cover_crop else {
        return best;
    };
    for &q_head in fp
        .query_windows
        .iter()
        .take(2)
        .chain(fp.query_bridge.iter())
    {
        let qh = layout_hash_u64(q_head);
        for &cw in c_wins {
            check_pair(qh, cw, CROP_HASH_DISTANCE, &mut best);
        }
    }
    for &c_head in c_wins.iter().take(2) {
        for &qw in &fp.query_windows {
            check_pair(layout_hash_u64(qw), c_head, CROP_HASH_DISTANCE, &mut best);
        }
    }
    for (&qw, &cw) in fp.query_windows.iter().zip(c_wins.iter()) {
        check_pair(layout_hash_u64(qw), cw, CROP_HASH_DISTANCE, &mut best);
    }
    best
}
