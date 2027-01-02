//! Films as pictures that move: GIF, WebP and PNG. Each picture holds only what has changed
//! since the one before.

use crate::Result;
use jie_core::canvas::over;
use jie_core::codec::encode_png_rgba;
use jie_core::geom::{Rect, rect};
use jie_core::image::Image;
use jie_core::webp;
use std::io::{Seek, SeekFrom, Write};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Gif,
    Webp,
    Png,
}

/// Channels that differ by no more than this look the same. Films bring a little noise along.
const SAME: i32 = 4;

/// A picture that waits to be written.
struct Cell {
    at: u64,
    long: u64,
    r: Rect,
    img: Image,
    /// Lies over what is there; otherwise it takes its place.
    over: bool,
}

pub struct Reel<W: Write + Seek> {
    to: W,
    kind: Kind,
    w: usize,
    h: usize,
    /// What is seen by now.
    old: Vec<u32>,
    cells: Vec<Cell>,
    /// Numbers in an animated PNG, and pictures in it.
    number: u32,
    count: u32,
    size: u64,
}

impl<W: Write + Seek> Reel<W> {
    pub fn new(to: W, kind: Kind, w: usize, h: usize, clear: bool) -> Result<Reel<W>> {
        let mut r = Reel { to, kind, w, h, old: Vec::new(), cells: Vec::new(), number: 0, count: 0, size: 0 };
        let mut o = Vec::new();
        match kind {
            Kind::Gif => {
                o.extend(b"GIF89a");
                o.extend((w as u16).to_le_bytes());
                o.extend((h as u16).to_le_bytes());
                // No table of colours for all. Again and again without an end.
                o.extend([0x70, 0, 0]);
                o.extend(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\0\0\0");
            }
            Kind::Webp => {
                if w > 16383 || h > 16383 {
                    return Err("WebP cannot hold a film this large".into());
                }
                o.extend(b"RIFF\0\0\0\0WEBPVP8X\x0A\0\0\0");
                o.extend([if clear { 0x12 } else { 2 }, 0, 0, 0]);
                o.extend(&(w as u32 - 1).to_le_bytes()[..3]);
                o.extend(&(h as u32 - 1).to_le_bytes()[..3]);
                o.extend(b"ANIM\x06\0\0\0\0\0\0\0\0\0");
            }
            Kind::Png => {
                o.extend(b"\x89PNG\r\n\x1a\n");
                let mut d = (w as u32).to_be_bytes().to_vec();
                d.extend((h as u32).to_be_bytes());
                d.extend([8, 6, 0, 0, 0]);
                chunk(&mut o, b"IHDR", &d);
                chunk(&mut o, b"acTL", &[0; 8]);
            }
        }
        r.put(&o)?;
        Ok(r)
    }

    fn put(&mut self, d: &[u8]) -> Result<()> {
        self.to.write_all(d)?;
        self.size += d.len() as u64;
        Ok(())
    }

    /// How much has been written so far.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// What is seen from `at` on, in thousandths of a second.
    pub fn add(&mut self, at: u64, px: &[u32]) -> Result<()> {
        let (w, h) = (self.w, self.h);
        let flat = |p: u32| if self.kind == Kind::Gif { over(0xFFFF_FFFF, p) } else { p };
        if self.old.is_empty() {
            self.old = px.iter().map(|p| flat(*p)).collect();
            let img = Image { w: w as i32, h: h as i32, px: self.old.clone() };
            self.cells.push(Cell { at, long: 0, r: img.rect(), img, over: false });
            return Ok(());
        }
        let near = |a: u32, b: u32| a == b || (0..4).all(|i| ((a >> (i * 8) & 255) as i32 - (b >> (i * 8) & 255) as i32).abs() <= SAME);
        // The smallest area that holds everything new.
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for y in 0..h {
            let (a, b) = (&self.old[y * w..][..w], &px[y * w..][..w]);
            if a == b {
                continue;
            }
            let new = |x: &usize| !near(a[*x], flat(b[*x]));
            let Some(l) = (0..w).find(new) else { continue };
            let r = (0..w).rfind(new).unwrap_or(l);
            (x0, x1) = (x0.min(l), x1.max(r + 1));
            (y0, y1) = (y0.min(y), y + 1);
        }
        if x0 >= x1 {
            return Ok(());
        }
        // WebP knows only even places.
        (x0, y0) = (x0 & !1, y0 & !1);
        let mut img = Image::new((x1 - x0) as i32, (y1 - y0) as i32);
        let mut solid = true;
        for y in y0..y1 {
            let row = img.row_mut((y - y0) as i32);
            for x in x0..x1 {
                let p = flat(px[y * w + x]);
                let old = &mut self.old[y * w + x];
                if !near(*old, p) {
                    (*old, row[x - x0]) = (p, p);
                    solid &= p >> 24 == 255;
                }
            }
        }
        if !solid {
            // Half of a colour cannot be laid over another half.
            for y in y0..y1 {
                img.row_mut((y - y0) as i32).copy_from_slice(&self.old[y * w + x0..y * w + x1]);
            }
        }
        if let Some(l) = self.cells.last_mut() {
            l.long = at - l.at;
        }
        // The newest stays, as nobody knows yet how long it is seen.
        if self.cells.len() > std::thread::available_parallelism().map_or(1, |n| n.get()).min(8) {
            let last = self.cells.len();
            self.write(last)?;
        }
        let r = rect(x0 as i32, y0 as i32, img.w, img.h);
        self.cells.push(Cell { at, long: 0, r, img, over: solid });
        Ok(())
    }

    /// Squeeze the first few at the same time, and write them one after the other.
    fn write(&mut self, n: usize) -> Result<()> {
        let cells: Vec<Cell> = self.cells.drain(..n).collect();
        let kind = self.kind;
        let done: Vec<Result<Vec<u8>>> = std::thread::scope(|s| {
            let all: Vec<_> = cells
                .iter()
                .map(|c| {
                    s.spawn(move || match kind {
                        Kind::Gif => Ok(gif(c)),
                        Kind::Webp => webp::encode(&c.img),
                        Kind::Png => encode_png_rgba(&c.img),
                    })
                })
                .collect();
            all.into_iter().map(|t| t.join().unwrap_or_else(|_| Err("it did not work".into()))).collect()
        });
        for (c, d) in cells.iter().zip(done) {
            let d = d?;
            let mut o = Vec::with_capacity(d.len() + 64);
            match kind {
                Kind::Gif => o = d,
                Kind::Webp => {
                    // Without the head of a file of its own.
                    let d = &d[12..];
                    o.extend(b"ANMF");
                    o.extend((d.len() as u32 + 16).to_le_bytes());
                    for v in [c.r.x as u32 / 2, c.r.y as u32 / 2, c.r.w as u32 - 1, c.r.h as u32 - 1, c.long as u32] {
                        o.extend(&v.to_le_bytes()[..3]);
                    }
                    o.push(if c.over { 0 } else { 2 });
                    o.extend(d);
                }
                Kind::Png => {
                    let mut f = self.number.to_be_bytes().to_vec();
                    self.number += 1;
                    for v in [c.r.w, c.r.h, c.r.x, c.r.y] {
                        f.extend((v as u32).to_be_bytes());
                    }
                    f.extend((c.long.min(65535) as u16).to_be_bytes());
                    f.extend(1000u16.to_be_bytes());
                    f.extend([0, c.over as u8]);
                    chunk(&mut o, b"fcTL", &f);
                    let mut at = 8;
                    while let Some(h) = d.get(at..at + 8) {
                        let n = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as usize;
                        if &h[4..] == b"IDAT" {
                            let data = &d[at + 8..at + 8 + n];
                            if self.count == 0 {
                                chunk(&mut o, b"IDAT", data);
                            } else {
                                let mut f = self.number.to_be_bytes().to_vec();
                                self.number += 1;
                                f.extend(data);
                                chunk(&mut o, b"fdAT", &f);
                            }
                        }
                        at += n + 12;
                    }
                }
            }
            self.count += 1;
            self.put(&o)?;
        }
        Ok(())
    }

    /// The film ends at `end`.
    pub fn finish(mut self, end: u64) -> Result<W> {
        if let Some(l) = self.cells.last_mut() {
            l.long = end.saturating_sub(l.at).max(20);
        }
        self.write(self.cells.len())?;
        let mut o = Vec::new();
        match self.kind {
            Kind::Gif => o.push(0x3B),
            Kind::Webp => {
                self.to.seek(SeekFrom::Start(4))?;
                self.to.write_all(&(self.size as u32 - 8).to_le_bytes())?;
            }
            Kind::Png => {
                chunk(&mut o, b"IEND", &[]);
                let mut d = self.count.to_be_bytes().to_vec();
                d.extend([0; 4]);
                let mut c = Vec::new();
                chunk(&mut c, b"acTL", &d);
                self.to.seek(SeekFrom::Start(33))?;
                self.to.write_all(&c)?;
            }
        }
        self.to.seek(SeekFrom::End(0))?;
        self.put(&o)?;
        self.to.flush()?;
        Ok(self.to)
    }
}

// ---- PNG ---------------------------------------------------------------------------------------

fn crc(d: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| std::array::from_fn(|n| (0..8).fold(n as u32, |c, _| if c & 1 != 0 { 0xEDB8_8320 ^ c >> 1 } else { c >> 1 })));
    !d.iter().fold(!0, |c, b| t[((c ^ *b as u32) & 255) as usize] ^ c >> 8)
}

fn chunk(o: &mut Vec<u8>, name: &[u8; 4], d: &[u8]) {
    o.extend((d.len() as u32).to_be_bytes());
    let at = o.len();
    o.extend(name);
    o.extend(d);
    let c = crc(&o[at..]);
    o.extend(c.to_be_bytes());
}

// ---- GIF ---------------------------------------------------------------------------------------

/// What stays as it was.
const CLEAR: u8 = 255;

fn gif(c: &Cell) -> Vec<u8> {
    let (colors, index) = few(&c.img, c.r);
    let bits = (colors.len().max(2) as u32).next_power_of_two().ilog2().max(2);
    // The one for what stays is the last of the table.
    let (bits, clear) =
        if c.over { if colors.len() < 1 << bits { (bits, (1 << bits) - 1) } else { (bits + 1, (1 << (bits + 1)) - 1) } } else { (bits, 0) };
    let mut o = vec![0x21, 0xF9, 4, 4 | c.over as u8];
    // Hundredths, without letting the rest add up.
    let long = ((c.at + c.long + 5) / 10 - (c.at + 5) / 10).clamp(2, 65535) as u16;
    o.extend(long.to_le_bytes());
    o.extend([clear as u8, 0, 0x2C]);
    for v in [c.r.x, c.r.y, c.r.w, c.r.h] {
        o.extend((v as u16).to_le_bytes());
    }
    o.push(0x80 | (bits - 1) as u8);
    for i in 0..1 << bits {
        let p = colors.get(i).copied().unwrap_or(0);
        o.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8]);
    }
    let seen = |i: u8| if i == CLEAR && c.over { clear as u8 } else { i };
    squeeze(index.into_iter().map(seen), bits, &mut o);
    o
}

/// The usual squeezing of GIF: runs that were seen before get a number.
fn squeeze(index: impl Iterator<Item = u8>, bits: u32, o: &mut Vec<u8>) {
    o.push(bits as u8);
    let mut block: Vec<u8> = Vec::with_capacity(255);
    let (mut acc, mut n) = (0u32, 0);
    let mut put = |v: u32, wide: u32, last: bool, o: &mut Vec<u8>| {
        acc |= v << n;
        n += wide;
        while n >= 8 || (last && n > 0) {
            block.push(acc as u8);
            (acc, n) = (acc >> 8, n.saturating_sub(8));
            if block.len() == 255 {
                o.push(255);
                o.append(&mut block);
            }
        }
        if last && !block.is_empty() {
            o.push(block.len() as u8);
            o.append(&mut block);
        }
    };
    let (reset, end) = (1u32 << bits, (1u32 << bits) + 1);
    const ROOM: usize = 1 << 14;
    let mut known = vec![(u32::MAX, 0u32); ROOM];
    let (mut next, mut wide) = (end + 1, bits + 1);
    put(reset, wide, false, o);
    let mut run = u32::MAX;
    for i in index {
        if run == u32::MAX {
            run = i as u32;
            continue;
        }
        let key = run << 8 | i as u32;
        let mut slot = (key.wrapping_mul(0x9E37_79B1) >> 18) as usize;
        while known[slot].0 != key && known[slot].0 != u32::MAX {
            slot = (slot + 1) % ROOM;
        }
        if known[slot].0 == key {
            run = known[slot].1;
            continue;
        }
        put(run, wide, false, o);
        run = i as u32;
        if next < 4096 {
            known[slot] = (key, next);
            if next == 1 << wide {
                wide += 1;
            }
            next += 1;
        } else {
            put(reset, wide, false, o);
            known.fill((u32::MAX, 0));
            (next, wide) = (end + 1, bits + 1);
        }
    }
    if run != u32::MAX {
        put(run, wide, false, o);
        if next == 1 << wide && wide < 12 {
            wide += 1;
        }
    }
    put(end, wide, true, o);
    o.push(0);
}

/// A table of no more than 255 colours that comes close, and the number of each pixel in it.
/// Those that are see-through get [`CLEAR`].
fn few(img: &Image, r: Rect) -> (Vec<u32>, Vec<u8>) {
    // As they are, when there are no more.
    let mut exact: Vec<u32> = Vec::with_capacity(256);
    let mut last = (0u32, CLEAR);
    let mut index = Vec::with_capacity(img.px.len());
    for &p in &img.px {
        if p != last.0 {
            let n = match exact.iter().position(|c| *c == p) {
                _ if p >> 24 == 0 => CLEAR,
                Some(i) => i as u8,
                None if exact.len() < 255 => {
                    exact.push(p);
                    (exact.len() - 1) as u8
                }
                None => break,
            };
            last = (p, n);
        }
        index.push(last.1);
    }
    if index.len() == img.px.len() {
        return (exact, index);
    }
    // How often each colour is there, rounded to six, seven and six bits.
    let slot = |p: u32| ((p >> 18 & 63) << 13 | (p >> 9 & 127) << 6 | (p >> 2 & 63)) as usize;
    let mut sums = vec![[0u32; 4]; 1 << 19];
    for p in img.px.iter().filter(|p| *p >> 24 != 0) {
        let s = &mut sums[slot(*p)];
        *s = [s[0] + 1, s[1].saturating_add(p >> 16 & 255), s[2].saturating_add(p >> 8 & 255), s[3].saturating_add(p & 255)];
    }
    let mut all: Vec<([f32; 3], f32)> = sums
        .iter()
        .filter(|s| s[0] > 0)
        // Many pixels of a colour count for more, but not for all.
        .map(|s| (std::array::from_fn(|i| s[i + 1] as f32 / s[0] as f32), (s[0] as f32).powf(0.7)))
        .collect();
    drop(sums);
    // Cut the box with the widest spread in two, again and again.
    let spread = |b: &[([f32; 3], f32)]| -> (f32, usize, f32) {
        let n: f32 = b.iter().map(|c| c.1).sum();
        let mean: [f32; 3] = std::array::from_fn(|i| b.iter().map(|c| c.0[i] * c.1).sum::<f32>() / n);
        let far: [f32; 3] = std::array::from_fn(|i| b.iter().map(|c| (c.0[i] - mean[i]).powi(2) * c.1).sum::<f32>() * [0.9, 1.4, 0.6][i]);
        let i = if far[1] >= far[0] && far[1] >= far[2] {
            1
        } else if far[0] >= far[2] {
            0
        } else {
            2
        };
        (far[i], i, mean[i])
    };
    let mut boxes = vec![(0, all.len(), spread(&all))];
    while boxes.len() < 255 {
        let Some(k) = (0..boxes.len()).filter(|k| boxes[*k].1 - boxes[*k].0 > 1).max_by(|a, b| boxes[*a].2.0.total_cmp(&boxes[*b].2.0)) else {
            break;
        };
        let (from, to, (_, side, mean)) = boxes[k];
        let part = &mut all[from..to];
        part.sort_unstable_by(|a, b| a.0[side].total_cmp(&b.0[side]));
        let m = from + part.partition_point(|c| c.0[side] <= mean).clamp(1, to - from - 1);
        boxes[k] = (from, m, spread(&all[from..m]));
        boxes.push((m, to, spread(&all[m..to])));
    }
    let colors: Vec<u32> = boxes
        .iter()
        .map(|(a, b, _)| {
            let b = &all[*a..*b];
            let n: f32 = b.iter().map(|c| c.1).sum();
            (0..3).fold(0xFF, |v, i| v << 8 | (b.iter().map(|c| c.0[i] * c.1).sum::<f32>() / n).round() as u32)
        })
        .collect();
    // Which is nearest, looked up once for each that comes.
    let mut nearest = vec![CLEAR; 1 << 19];
    let mut find = |p: u32| {
        let s = slot(p);
        if nearest[s] == CLEAR {
            let far = |c: u32| {
                let d = |i: u32| (c >> i & 255) as i32 - (p >> i & 255) as i32;
                d(16).pow(2) * 9 + d(8).pow(2) * 14 + d(0).pow(2) * 6
            };
            nearest[s] = (0..colors.len()).min_by_key(|i| far(colors[*i])).unwrap_or(0) as u8;
        }
        nearest[s]
    };
    // A fixed pattern hides the steps in soft blends, and stands still while the film plays.
    const GRID: [i32; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    let index = (img.px.iter().enumerate())
        .map(|(i, &p)| {
            if p >> 24 == 0 {
                return CLEAR;
            }
            let flat = find(p);
            let c = colors[flat as usize];
            if (0..3).all(|i| ((c >> (i * 8) & 255) as i32 - (p >> (i * 8) & 255) as i32).abs() < 2) {
                return flat;
            }
            let (x, y) = (i as i32 % img.w + r.x, i as i32 / img.w + r.y);
            let d = (GRID[((y & 3) * 4 + (x & 3)) as usize] * 2 - 15) * 2 / 5;
            find((0..3).fold(0xFF00_0000, |v, i| v | (((p >> (i * 8) & 255) as i32 + d).clamp(0, 255) as u32) << (i * 8)))
        })
        .collect();
    (colors, index)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A ball over a soft blend, with something see-through around it if asked for.
    pub fn scene(w: usize, h: usize, t: usize, clear: bool) -> Vec<u32> {
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as i32, (i / w) as i32);
                let edge = x.min(y).min(w as i32 - 1 - x).min(h as i32 - 1 - y);
                let a = if clear { (edge * 40).min(255) as u32 } else { 255 };
                let (dx, dy) = (x - 20 - t as i32 * 7, y - h as i32 / 2);
                let p = if dx * dx + dy * dy < 150 {
                    0x00E0_3050
                } else {
                    ((x * 255 / w as i32) as u32) << 16 | ((y * 255 / h as i32) as u32) << 8 | 0x60
                };
                jie_core::canvas::premul(a << 24 | p)
            })
            .collect()
    }

    #[test]
    fn writes_all_kinds() {
        for (kind, ext) in [(Kind::Gif, "gif"), (Kind::Webp, "webp"), (Kind::Png, "png")] {
            for clear in [false, true] {
                let mut r = Reel::new(std::io::Cursor::new(Vec::new()), kind, 161, 91, clear).unwrap();
                for t in 0..12 {
                    r.add(t as u64 * 66, &scene(161, 91, t / 2 * 2, clear)).unwrap();
                }
                let d = r.finish(800).unwrap().into_inner();
                assert!(d.len() > 2000);
                if let Some(f) = std::env::var_os("JIE_OUT") {
                    std::fs::write(std::path::Path::new(&f).join(format!("{clear}.{ext}")), d).unwrap();
                }
            }
        }
    }
}
