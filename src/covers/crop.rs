// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Crop-tolerant second cover fingerprint using border trimming and a
//! multi-window integer 2D-DCT perceptual hash (`cover_crop_hash`).

use image::DynamicImage;

use super::{Opened, orient_luma, to_luma};

/// Minimum width and height (pixels) required for crop-tolerant matching.
pub const MIN_CROP_EDGE: u32 = 16;

/// Number of 64-bit hashes packed in `cover_crop_hash`: untrimmed full,
/// trimmed full, and 28 canonical crop windows.
pub const CROP_WINDOW_COUNT: usize = 30;
pub const CROP_HASH_HEX_LEN: usize = CROP_WINDOW_COUNT * 16;

/// Maximum Hamming distance for matching a 63-bit AC pHash window. Measured on
/// 1,736 synthetic variants of 62 real public covers (4 December 2026): at 8
/// bits no variant matched a different cover (9 did at 10), and 84% of
/// the 10% crop variants matched their own cover (58% at the former 6 bits).
/// One set of edited copies, not photographs taken by people.
pub const CROP_HASH_DISTANCE: u32 = 8;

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
/// Peak allocation is `(w + 1) * (h + 1) * 8` bytes; `u64` avoids overflow
/// when `w * h * 255 > u32::MAX`. Above `SAT_MAX_PIXELS`, `PixelSum::Direct`
/// computes identical cell sums with zero heap allocation.
const SAT_MAX_PIXELS: usize = 4_000_000;

struct Sat {
    stride: usize,
    data: Vec<u64>,
}

enum PixelSum<'a> {
    Sat(Sat),
    Direct { w: usize, luma: &'a [u8] },
}

impl<'a> PixelSum<'a> {
    fn new_within(w: usize, h: usize, luma: &'a [u8], max_sat_pixels: usize) -> Self {
        if w * h <= max_sat_pixels {
            Self::Sat(Sat::new(w, h, luma))
        } else {
            Self::Direct { w, luma }
        }
    }

    fn downsample_32x32(&self, x0: usize, y0: usize, cw: usize, ch: usize) -> [i64; 32 * 32] {
        match self {
            Self::Sat(sat) => sat.downsample_32x32(x0, y0, cw, ch),
            Self::Direct { w, luma } => downsample_32x32_direct(*w, luma, x0, y0, cw, ch),
        }
    }
}

fn downsample_32x32_direct(
    w: usize,
    luma: &[u8],
    x0: usize,
    y0: usize,
    cw: usize,
    ch: usize,
) -> [i64; 32 * 32] {
    let mut out = [0i64; 32 * 32];
    for gy in 0..32 {
        let sy0 = y0 + (gy * ch) / 32;
        let sy1 = (y0 + ((gy + 1) * ch) / 32).max(sy0 + 1);
        for gx in 0..32 {
            let sx0 = x0 + (gx * cw) / 32;
            let sx1 = (x0 + ((gx + 1) * cw) / 32).max(sx0 + 1);
            let mut sum = 0u64;
            for sy in sy0..sy1 {
                for &p in &luma[sy * w + sx0..sy * w + sx1] {
                    sum += u64::from(p);
                }
            }
            let area = ((sx1 - sx0) * (sy1 - sy0)) as u64;
            out[gy * 32 + gx] = ((sum * CELL_SCALE + area / 2) / area) as i64;
        }
    }
    out
}

const CELL_SCALE: u64 = 1 << 12;

// Exact integer-scaled `round(cos(k * pi / 64) * 2^24)` for `k in 0..=32`.
const COS_Q64: [i64; 33] = [
    16_777_216, 16_757_007, 16_696_429, 16_595_628, 16_454_846, 16_274_424, 16_054_795, 15_796_488,
    15_500_126, 15_166_424, 14_796_184, 14_390_298, 13_949_745, 13_475_586, 12_968_963, 12_431_097,
    11_863_283, 11_266_890, 10_643_353, 9_994_176, 9_320_922, 8_625_213, 7_908_725, 7_173_184,
    6_420_363, 5_652_074, 4_870_169, 4_076_531, 3_273_072, 2_461_729, 1_644_455, 823_219, 0,
];

fn cos_term(u: usize, x: usize) -> i64 {
    let k = ((2 * x + 1) * u) & 127;
    if k <= 32 {
        COS_Q64[k]
    } else if k <= 64 {
        -COS_Q64[64 - k]
    } else if k <= 96 {
        -COS_Q64[k - 64]
    } else {
        COS_Q64[128 - k]
    }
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

    fn downsample_32x32(&self, x0: usize, y0: usize, cw: usize, ch: usize) -> [i64; 32 * 32] {
        let mut out = [0i64; 32 * 32];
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
                let area = ((sx1 - sx0) * (sy1 - sy0)) as u64;
                out[gy * 32 + gx] = ((sum * CELL_SCALE + area / 2) / area) as i64;
            }
        }
        out
    }
}

fn phash_sat(pixels: &PixelSum<'_>, x0: usize, y0: usize, cw: usize, ch: usize) -> u64 {
    let grid = pixels.downsample_32x32(x0, y0, cw, ch);
    let (mut min_v, mut max_v) = (i64::MAX, i64::MIN);
    for &g in &grid {
        min_v = min_v.min(g);
        max_v = max_v.max(g);
    }
    if max_v - min_v <= 2 * CELL_SCALE as i64 {
        return 0;
    }
    let mut row_dct = [0i64; 32 * 8];
    for (y, row) in grid.as_chunks::<32>().0.iter().enumerate() {
        for u in 0..8 {
            let mut sum = 0i64;
            for (x, &g) in row.iter().enumerate() {
                sum += g * cos_term(u, x);
            }
            row_dct[y * 8 + u] = sum;
        }
    }
    let mut ac = [0i128; 63];
    let mut idx = 0usize;
    for v in 0..8 {
        for u in 0..8 {
            if u == 0 && v == 0 {
                continue;
            }
            let mut sum = 0i128;
            for y in 0..32 {
                sum += i128::from(row_dct[y * 8 + u]) * i128::from(cos_term(v, y));
            }
            ac[idx] = sum;
            idx += 1;
        }
    }
    let mut sorted = ac;
    sorted.sort_unstable();
    let median = sorted[31];
    let mut bits: u64 = 0;
    for value in ac {
        bits = (bits << 1) | u64::from(value > median);
    }
    bits
}

struct WindowFrame<'a> {
    pixels: PixelSum<'a>,
    w: usize,
    h: usize,
    bounds: WindowSpec,
}

impl<'a> WindowFrame<'a> {
    fn new(w: usize, h: usize, luma: &'a [u8]) -> Self {
        Self {
            pixels: PixelSum::new_within(w, h, luma, SAT_MAX_PIXELS),
            w,
            h,
            bounds: trim_borders(w, h, luma),
        }
    }
}

fn map_windows(frame: &WindowFrame<'_>, specs: &[WindowSpec]) -> Vec<u64> {
    let (bx, by, bw, bh) = frame.bounds;
    specs
        .iter()
        .map(|&(xp, yp, wp, hp)| {
            let x0 = bx + (bw * xp) / 1000;
            let y0 = by + (bh * yp) / 1000;
            let cw = ((bw * wp) / 1000).max(1).min(frame.w - x0);
            let ch = ((bh * hp) / 1000).max(1).min(frame.h - y0);
            phash_sat(&frame.pixels, x0, y0, cw, ch)
        })
        .collect()
}

fn window_hashes(frame: &WindowFrame<'_>) -> Vec<u64> {
    let (bx, by, bw, bh) = frame.bounds;
    let mut out = Vec::with_capacity(CROP_WINDOW_COUNT);
    out.push(phash_sat(&frame.pixels, 0, 0, frame.w, frame.h));
    out.push(phash_sat(&frame.pixels, bx, by, bw, bh));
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

/// Ordered match score: full-image evidence (`tier = 0`) ahead of whole-side
/// crop evidence (`tier = 1`) ahead of sub-window matches (`tier = 2`), then
/// smaller Hamming distance and more agreeing window pairs.
#[derive(Clone, Copy)]
pub struct CropScore {
    pub tier: u8,
    pub distance: u32,
    pub hits: u32,
}

fn dhash_tier(d: u32) -> u8 {
    u8::from(d > 4)
}

fn tier0(_: u32) -> u8 {
    0
}

fn tier1(_: u32) -> u8 {
    1
}

fn tier2(_: u32) -> u8 {
    2
}

fn record_match(
    a: Option<u64>,
    b: Option<u64>,
    limit: u32,
    tier: fn(u32) -> u8,
    best: &mut Option<CropScore>,
) {
    let (Some(a), Some(b)) = (a, b) else {
        return;
    };
    let d = (a ^ b).count_ones();
    if d > limit {
        return;
    }
    let candidate = (tier(d), d);
    *best = Some(match *best {
        Some(mut cur) => {
            cur.hits += 1;
            if candidate < (cur.tier, cur.distance) {
                cur.tier = candidate.0;
                cur.distance = candidate.1;
            }
            cur
        }
        None => CropScore {
            tier: candidate.0,
            distance: candidate.1,
            hits: 1,
        },
    });
}

/// Best ranked match score between a query and an album's `cover_hash` (within
/// `dhash_limit`) and `cover_crop_hash` (within `CROP_HASH_DISTANCE`).
pub fn min_crop_score(
    fp: &CropFingerprint,
    cover_dhash: Option<u64>,
    cover_crop: Option<&[Option<u64>]>,
    dhash_limit: u32,
) -> Option<CropScore> {
    let mut best: Option<CropScore> = None;
    record_match(
        fp.full_dhash,
        cover_dhash,
        dhash_limit,
        dhash_tier,
        &mut best,
    );
    record_match(
        fp.trimmed_dhash,
        cover_dhash,
        dhash_limit,
        dhash_tier,
        &mut best,
    );
    let Some(c_wins) = cover_crop else {
        return best;
    };
    let (q_heads, q_rest) = fp.query_windows.split_at(2.min(fp.query_windows.len()));
    let (c_heads, c_rest) = c_wins.split_at(2.min(c_wins.len()));
    for &q_head in q_heads {
        let qh = layout_hash_u64(q_head);
        for &ch in c_heads {
            record_match(qh, ch, CROP_HASH_DISTANCE, tier0, &mut best);
        }
        for &cw in c_rest {
            record_match(qh, cw, CROP_HASH_DISTANCE, tier1, &mut best);
        }
    }
    for &c_head in c_heads {
        for &qw in q_rest {
            record_match(
                layout_hash_u64(qw),
                c_head,
                CROP_HASH_DISTANCE,
                tier1,
                &mut best,
            );
        }
    }
    for &qb in &fp.query_bridge {
        let qh = layout_hash_u64(qb);
        for &cw in c_wins {
            record_match(qh, cw, CROP_HASH_DISTANCE, tier2, &mut best);
        }
    }
    for (&qw, &cw) in q_rest.iter().zip(c_rest.iter()) {
        record_match(
            layout_hash_u64(qw),
            cw,
            CROP_HASH_DISTANCE,
            tier2,
            &mut best,
        );
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_pixel_sum_matches_sat_exactly() {
        let (w, h) = (96usize, 80usize);
        let luma: Vec<u8> = (0..w * h)
            .map(|i| (((i % w) * 13 + (i / w) * 29 + i / 7) % 256) as u8)
            .collect();
        let sat = PixelSum::new_within(w, h, &luma, usize::MAX);
        let direct = PixelSum::new_within(w, h, &luma, 0);
        for &(xp, yp, wp, hp) in &WINDOWS {
            let x0 = (w * xp) / 1000;
            let y0 = (h * yp) / 1000;
            let cw = ((w * wp) / 1000).max(1).min(w - x0);
            let ch = ((h * hp) / 1000).max(1).min(h - y0);
            assert_eq!(
                sat.downsample_32x32(x0, y0, cw, ch),
                direct.downsample_32x32(x0, y0, cw, ch)
            );
        }
        // Small windows below 32 px exercise the `.max(sy0 + 1)` / `.max(sx0 + 1)` clamps.
        for (x0, y0, cw, ch) in [(0, 0, 16, 16), (10, 12, 17, 23)] {
            assert_eq!(
                sat.downsample_32x32(x0, y0, cw, ch),
                direct.downsample_32x32(x0, y0, cw, ch)
            );
        }
    }
}
