//! ProRes 4444, the film format of editing programs: every picture stands for itself, hardly
//! anything is lost, and it can be see-through.

use crate::bits::Bits;
use crate::mp4::{Codec, Track};
use crate::take::TICKS;

/// Big blocks side by side in a slice.
const SLICE: usize = 8;
/// Size of the steps. At this one nobody sees them.
const STEP: f32 = 5.0;

pub fn track(w: usize, h: usize) -> Track {
    Track { codec: Codec::ProRes(*b"ap4h"), setup: Vec::new(), rate: TICKS, size: (w as u32, h as u32), name: "Picture" }
}

/// One picture. What is see-through stays so if `clear`.
pub fn encode(px: &[u32], w: usize, h: usize, clear: bool) -> Vec<u8> {
    let (mw, mh) = (w.div_ceil(16), h.div_ceil(16));
    // At the right edge the slices get narrower.
    let mut row: Vec<(usize, usize)> = Vec::new();
    let (mut x, mut wide) = (0, SLICE);
    while x < mw {
        while wide > mw - x {
            wide /= 2;
        }
        row.push((x, wide));
        x += wide;
    }
    let n = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    let per = mh.div_ceil(n);
    let row = &row;
    let slices: Vec<Vec<u8>> = std::thread::scope(|s| {
        let all: Vec<_> = (0..mh)
            .step_by(per)
            .map(|from| {
                s.spawn(move || {
                    let rows = from..(from + per).min(mh);
                    rows.flat_map(|y| row.iter().map(move |(x, n)| slice(px, (w, h), (x * 16, y * 16), *n, clear))).collect::<Vec<_>>()
                })
            })
            .collect();
        all.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    });
    let body: usize = slices.iter().map(|s| s.len() + 2).sum();
    let mut o = Vec::with_capacity(body + 36);
    o.extend((body as u32 + 36).to_be_bytes());
    o.extend(b"icpf");
    o.extend([0, 20, 0, 1]);
    o.extend(b"jie0");
    o.extend((w as u16).to_be_bytes());
    o.extend((h as u16).to_be_bytes());
    // All colours for every pixel; the colours of HD television.
    o.extend([0xC0, 0, 1, 1, 1, if clear { 2 } else { 0 }, 0, 0]);
    o.push(0x40);
    o.extend((body as u32 + 8).to_be_bytes());
    o.extend((slices.len() as u16).to_be_bytes());
    o.push((SLICE.ilog2() as u8) << 4);
    slices.iter().for_each(|s| o.extend((s.len() as u16).to_be_bytes()));
    slices.iter().for_each(|s| o.extend(s));
    o
}

fn slice(px: &[u32], (w, h): (usize, usize), (x0, y0): (usize, usize), n: usize, clear: bool) -> Vec<u8> {
    let wide = n * 16;
    // Brightness, two colours and how solid, 16 rows of each.
    let mut p = [0f32; SLICE * 256 * 3];
    let mut a = [0u8; SLICE * 256];
    for y in 0..16 {
        let line = &px[(y0 + y).min(h - 1) * w..][..w];
        for x in 0..wide {
            let c = line[(x0 + x).min(w - 1)];
            let solid = c >> 24;
            let k = if solid == 0 { 0.0 } else { 1.0 / solid as f32 };
            let [r, g, b] = [16, 8, 0].map(|s| (c >> s & 255) as f32 * k);
            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let i = y * wide + x;
            // From -256 to 255, of which the ends are not used.
            p[i] = (16.0 + 219.0 * l) * 2.0 - 256.0;
            p[SLICE * 256 + i] = 448.0 * (b - l) / 1.8556;
            p[SLICE * 512 + i] = 448.0 * (r - l) / 1.5748;
            a[i] = solid as u8;
        }
    }
    let mut parts: Vec<Vec<u8>> = (0..3)
        .map(|k| {
            let p = &p[SLICE * 256 * k..][..wide * 16];
            let mut blocks = Vec::with_capacity(n * 4);
            for m in 0..n {
                for (x, y) in if k == 0 { [(0, 0), (8, 0), (0, 8), (8, 8)] } else { [(0, 0), (0, 8), (8, 0), (8, 8)] } {
                    blocks.push(waves(p, wide, y * wide + m * 16 + x));
                }
            }
            numbers(&blocks)
        })
        .collect();
    if clear {
        parts.push(solid(&a[..wide * 16]));
    }
    let mut o = vec![if clear { 64 } else { 48 }, STEP as u8];
    for p in &parts[..parts.len() - 1] {
        o.extend((p.len() as u16).to_be_bytes());
    }
    parts.iter().for_each(|p| o.extend(p));
    o
}

/// Eight by eight as a sum of waves, in whole steps.
fn waves(p: &[f32], wide: usize, at: usize) -> [i32; 64] {
    static TABLE: std::sync::OnceLock<[[f32; 8]; 8]> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| {
        std::array::from_fn(|u| {
            let k = if u == 0 { 0.5f32.sqrt() } else { 1.0 } / 2.0;
            std::array::from_fn(|x| k * ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0).cos())
        })
    });
    let mut half = [[0f32; 8]; 8];
    for (y, half) in half.iter_mut().enumerate() {
        let row = &p[at + y * wide..][..8];
        for (u, t) in t.iter().enumerate() {
            half[u] = (0..8).map(|x| row[x] * t[x]).sum();
        }
    }
    let mut out = [0; 64];
    for (v, t) in t.iter().enumerate() {
        let mut sum = [0f32; 8];
        for (y, k) in t.iter().enumerate() {
            for u in 0..8 {
                sum[u] += half[y][u] * k;
            }
        }
        for u in 0..8 {
            // Small ones are rounded down a little more: they cost much and show little.
            let q = sum[u] * (8.0 / 4.0 / STEP);
            let round = if u + v == 0 { 0.5 } else { 0.4 };
            out[v * 8 + u] = (q.abs() + round) as i32 * if q < 0.0 { -1 } else { 1 };
        }
    }
    out
}

const ORDER: [u8; 64] = [
    0, 1, 8, 9, 2, 3, 10, 11, 16, 17, 24, 25, 18, 19, 26, 27, 4, 5, 12, 20, 13, 6, 7, 14, 21, 28, 29, 22, 15, 23, 30, 31, 32, 33, 40, 48, 41, 34, 35,
    42, 49, 56, 57, 50, 43, 36, 37, 44, 51, 58, 59, 52, 45, 38, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// A number in one of many ways to write it, named by a byte: where one way of writing ends,
/// and how each of the two goes on.
fn put(b: &mut Bits, way: u8, v: u32) {
    let (ends, rice, exp) = ((way & 3) as u32 + 1, (way >> 5) as u32, (way >> 2 & 7) as u32);
    let from = ends << rice;
    if v >= from {
        let v = v - from + (1 << exp);
        let n = v.ilog2();
        b.put(0, n - exp + ends);
        b.put(v, n + 1);
    } else {
        b.put(0, v >> rice);
        b.put(1, 1);
        b.put(v & ((1 << rice) - 1), rice);
    }
}

fn numbers(blocks: &[[i32; 64]]) -> Vec<u8> {
    let mut b = Bits::default();
    let fold = |v: i32| ((v * 2) ^ (v >> 31)) as u32;
    let (mut old, mut way, mut sign) = (blocks[0][0], 5, 0);
    put(&mut b, 0xB8, fold(old));
    for k in &blocks[1..] {
        let d = k[0] - old;
        let code = fold((d ^ sign) - sign);
        put(&mut b, [0x04, 0x28, 0x28, 0x4D, 0x4D, 0x70, 0x70][way], code);
        (old, way, sign) = (k[0], code.min(6) as usize, d >> 31);
    }
    let (mut run, mut last, mut level) = (0, 4, 2);
    for i in &ORDER[1..] {
        for k in blocks {
            let v = k[*i as usize];
            if v == 0 {
                run += 1;
                continue;
            }
            let n = v.unsigned_abs();
            put(&mut b, [6, 6, 5, 5, 4, 0x29, 0x29, 0x29, 0x29, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x4C][last], run);
            put(&mut b, [4, 0x0A, 5, 6, 4, 0x28, 0x28, 0x28, 0x28, 0x4C][level], n - 1);
            b.put((v < 0) as u32, 1);
            (last, level, run) = (run.min(15) as usize, n.min(9) as usize, 0);
        }
    }
    b.pad()
}

/// How solid each pixel is: how much it differs from the one before, and for how long not.
fn solid(a: &[u8]) -> Vec<u8> {
    let mut b = Bits::default();
    let mut old = 0xFFFFu32;
    let mut i = 0;
    while i < a.len() {
        let v = a[i] as u32 * 257;
        let d = v.wrapping_sub(old) as i32;
        // All sixteen bits wrap around.
        let near = (d << 16) >> 16;
        if near == 0 || near.abs() > 64 {
            b.put(1, 1);
            b.put(near as u32 & 0xFFFF, 16);
        } else {
            b.put(0, 1);
            b.put(near.unsigned_abs() - 1, 6);
            b.put((near < 0) as u32, 1);
        }
        old = v;
        let run = a[i + 1..].iter().take_while(|n| **n == a[i]).count();
        i += run + 1;
        if run == 0 {
            b.put(1, 1);
        } else {
            b.put(0, 1);
            b.put(run as u32, if run < 16 { 4 } else { 15 });
        }
    }
    b.pad()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mp4::{Sample, Writer};

    #[test]
    fn writes_a_film() {
        for clear in [false, true] {
            let (w, h) = (214, 120);
            let mut f = Writer::new(std::io::Cursor::new(Vec::new()), vec![track(w, h)], true).unwrap();
            for t in 0..10 {
                let px = crate::reel::tests::scene(w, h, t, clear);
                f.push(Sample { track: 0, at: t as u64 * 3000, key: true, data: encode(&px, w, h, clear) }).unwrap();
                if let (Some(o), 3) = (std::env::var_os("JIE_OUT"), t) {
                    let img = jie_core::image::Image { w: w as i32, h: h as i32, px };
                    std::fs::write(std::path::Path::new(&o).join(format!("{clear}.png")), jie_core::codec::encode_png_rgba(&img).unwrap()).unwrap();
                }
            }
            let d = f.finish().unwrap().into_inner();
            assert!(d.len() > 20_000);
            if let Some(f) = std::env::var_os("JIE_OUT") {
                std::fs::write(std::path::Path::new(&f).join(format!("{clear}.mov")), d).unwrap();
            }
        }
    }
}
