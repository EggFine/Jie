//! Reads what the encoder next door writes, and only that.

use super::*;
use crate::bits::Reader;

pub struct Decoder {
    mw: usize,
    mh: usize,
    seen: Planes,
}

/// Slices, each with the row of big blocks it begins at.
type Slice = (usize, Vec<u8>);

impl Decoder {
    pub fn new(w: usize, h: usize) -> Decoder {
        let (mw, mh) = (w.div_ceil(16), h.div_ceil(16));
        Decoder { mw, mh, seen: Planes::new(mw * 16, mh * 16) }
    }

    /// The next picture, as it lies in a film file. It may be larger than what is shown.
    pub fn decode(&mut self, d: &[u8]) -> Option<&Planes> {
        let mut slices: Vec<Slice> = Vec::new();
        let mut at = 0;
        while let Some(n) = d.get(at..at + 4) {
            let n = u32::from_be_bytes([n[0], n[1], n[2], n[3]]) as usize;
            let unit = d.get(at + 4..at + 4 + n)?;
            at += 4 + n;
            if matches!(unit.first()? & 31, 1 | 5) {
                let raw = without_guards(unit);
                let first = Reader::new(&raw[1..]).ue() as usize;
                slices.push((first / self.mw, raw));
            }
        }
        if slices.first()?.0 != 0 || slices.iter().any(|s| s.0 >= self.mh) || slices.windows(2).any(|s| s[0].0 >= s[1].0) {
            return None;
        }
        let mut next = Planes::new(self.mw * 16, self.mh * 16);
        let (wide, old) = (self.mw, &self.seen);
        let ok = std::thread::scope(|s| {
            let [mut y, mut u, mut v] = next.p.each_mut().map(|p| &mut p[..]);
            let mut all = Vec::new();
            for (i, (top, raw)) in slices.iter().enumerate() {
                let rows = slices.get(i + 1).map_or(self.mh, |n| n.0) - top;
                let (a, b, c);
                (a, y) = std::mem::take(&mut y).split_at_mut(rows * wide * 256);
                (b, u) = std::mem::take(&mut u).split_at_mut(rows * wide * 64);
                (c, v) = std::mem::take(&mut v).split_at_mut(rows * wide * 64);
                let g = Grid { mw: wide, done: vec![Done::default(); wide * rows], out: [a, b, c] };
                all.push(s.spawn(move || slice(raw, g, *top, rows, old)));
            }
            all.into_iter().fold(true, |ok, t| ok & t.join().is_ok_and(|r| r.is_some()))
        });
        if !ok {
            return None;
        }
        self.seen = next;
        Some(&self.seen)
    }
}

fn slice(raw: &[u8], mut g: Grid, top: usize, rows: usize, old: &Planes) -> Option<()> {
    let mut r = Reader::new(&raw[1..]);
    let key = raw[0] & 31 == 5;
    r.ue();
    r.ue();
    r.ue();
    r.get(4);
    if key {
        r.ue();
        r.get(2);
    } else {
        r.get(3);
    }
    let qp = (26 + r.se()).clamp(0, 51) as usize;
    r.ue();
    let mut skip = if key { 0 } else { r.ue() };
    for y in 0..rows {
        for x in 0..g.mw {
            if r.over() {
                return None;
            }
            if skip > 0 {
                skip -= 1;
                let v = g.skip_to(x, y);
                g.check(x, y, top, v, old)?;
                g.lay(x, y, top, v, old);
                let me = y * g.mw + x;
                g.done[me].how = How::Moved(v.0, v.1);
                continue;
            }
            block(&mut r, &mut g, (x, y, top), qp, key, old)?;
            if !key {
                skip = r.ue();
            }
        }
    }
    Some(())
}

impl Grid<'_> {
    fn check(&self, x: usize, y: usize, top: usize, v: (i16, i16), old: &Planes) -> Option<()> {
        let (l, t) = (x as i32 * 16 + v.0 as i32, (top + y) as i32 * 16 + v.1 as i32);
        (l >= 0 && t >= 0 && l + 16 <= old.w as i32 && t + 16 <= old.h as i32).then_some(())
    }
}

fn block(r: &mut Reader, g: &mut Grid, (x, y, top): (usize, usize, usize), qp: usize, key: bool, old: &Planes) -> Option<()> {
    let me = y * g.mw + x;
    let qc = CHROMA_QP[qp] as usize;
    let kind = r.ue();
    let more = if key { 0 } else { 5 };
    let mut blocks = [[0i32; 16]; 16];
    let (parts, intra);
    if kind < more {
        let m = g.middle(x, y);
        let v = ((m.0 as i32 + r.se() / 4) as i16, (m.1 as i32 + r.se() / 4) as i16);
        parts = *INTER_PARTS.get(r.ue() as usize)? as u32;
        if parts > 0 {
            r.se();
        }
        g.check(x, y, top, v, old)?;
        g.done[me] = Done { how: How::Moved(v.0, v.1), ..Done::default() };
        g.lay(x, y, top, v, old);
        for (i, b) in blocks.iter_mut().enumerate().filter(|(i, _)| parts & 1 << (i / 4) != 0) {
            g.take(r, x, y, i, b, 0)?;
            restore(b, qp, 0);
            backward(b);
            let (bx, by) = ORDER[i];
            g.add(0, x * 16 + bx * 4, y * 16 + by * 4, b);
        }
        return colour(r, g, x, y, qc, parts >> 4);
    }
    let kind = kind - more;
    g.done[me] = Done { how: How::Small, ..Done::default() };
    let wide = g.mw * 16;
    if kind == 0 {
        for i in 0..16 {
            let likely = g.likely(x, y, i);
            let m = if r.get(1) == 1 {
                likely
            } else {
                let m = r.get(3) as u8;
                m + (m >= likely) as u8
            };
            g.done[me].modes[i] = m;
        }
        intra = r.ue();
        parts = *INTRA_PARTS.get(r.ue() as usize)? as u32;
        if parts > 0 {
            r.se();
        }
        for (i, b) in blocks.iter_mut().enumerate().filter(|(i, _)| parts & 1 << (i / 4) != 0) {
            g.take(r, x, y, i, b, 0)?;
        }
        for (i, (bx, by)) in ORDER.iter().enumerate() {
            let (px, py) = (x * 16 + bx * 4, y * 16 + by * 4);
            let (above, left) = g.edges(0, px, py, 4);
            let p = guess(above, left.as_ref(), 4, g.done[me].modes[i])?;
            let b = &mut blocks[i];
            restore(b, qp, 0);
            backward(b);
            for k in 0..16 {
                g.out[0][(py + k / 4) * wide + px + k % 4] = (p[k] as i32 + b[k]).clamp(0, 255) as u8;
            }
        }
    } else {
        let k = kind - 1;
        let (m, any) = ((k % 4) as u8, k >= 12);
        parts = (k / 4 % 3) << 4;
        g.done[me].how = How::Whole(m);
        intra = r.ue();
        r.se();
        let mut s = [0i32; 16];
        let full = g.full(x, y, 0);
        take(r, &mut s, 0, Some(full))?;
        for (i, b) in blocks.iter_mut().enumerate().filter(|_| any) {
            g.take(r, x, y, i, b, 1)?;
        }
        hadamard(&mut s);
        let (above, left) = g.edges(0, x * 16, y * 16, 16);
        let p = guess(above, left.as_ref(), 16, m)?;
        for (i, (bx, by)) in ORDER.iter().enumerate() {
            let b = &mut blocks[i];
            restore(b, qp, 1);
            b[0] = whole_sum(s[by * 4 + bx], qp);
            backward(b);
            for (k, v) in b.iter().enumerate() {
                let (px, py) = (bx * 4 + k % 4, by * 4 + k / 4);
                g.out[0][(y * 16 + py) * wide + x * 16 + px] = (p[py * 16 + px] as i32 + v).clamp(0, 255) as u8;
            }
        }
    }
    for p in 1..3 {
        let (above, left) = g.edges(p, x * 8, y * 8, 8);
        let c = match intra {
            0 => quarters(above, left.as_ref()),
            1 => guess(above, left.as_ref(), 8, 1)?,
            _ => guess(above, left.as_ref(), 8, 0)?,
        };
        for r in 0..8 {
            g.out[p][(y * 8 + r) * wide / 2 + x * 8..][..8].copy_from_slice(&c[r * 8..][..8]);
        }
    }
    colour(r, g, x, y, qc, parts >> 4)
}

fn colour(r: &mut Reader, g: &mut Grid, x: usize, y: usize, qc: usize, much: u32) -> Option<()> {
    if much == 0 {
        return Some(());
    }
    let (mut dc, mut ac) = ([[0i32; 4]; 2], [[[0i32; 16]; 4]; 2]);
    for d in &mut dc {
        let mut b = [0; 16];
        take(r, &mut b, 0, None)?;
        d.copy_from_slice(&b[..4]);
    }
    if much == 2 {
        for (i, b) in ac.as_flattened_mut().iter_mut().enumerate() {
            g.take(r, x, y, 16 + i, b, 1)?;
        }
    }
    g.add_colour(x, y, qc, &dc, &mut ac);
    Some(())
}

impl Grid<'_> {
    /// The numbers of small block `i`, from position `from` on.
    fn take(&mut self, r: &mut Reader, x: usize, y: usize, i: usize, b: &mut Block, from: usize) -> Option<()> {
        let full = self.full(x, y, i);
        self.done[y * self.mw + x].counts[i] = take(r, b, from, Some(full))?;
        Some(())
    }
}

/// The entry of a table that the next bits stand for.
fn look(r: &mut Reader, len: &[u8], code: &[u8]) -> Option<usize> {
    let bits = r.look();
    let i = len.iter().zip(code).position(|(n, c)| *n > 0 && bits >> (32 - *n as u32) == *c as u32)?;
    r.skip(len[i] as u32);
    Some(i)
}

fn take(r: &mut Reader, b: &mut Block, from: usize, full: Option<u8>) -> Option<u8> {
    let (n, ones) = match full {
        None => look(r, &DC_TOKEN_LEN, &DC_TOKEN).map(|i| (i / 4, i % 4))?,
        Some(f) if f >= 8 => match r.get(6) as usize {
            3 => (0, 0),
            v => (v / 4 + 1, v % 4),
        },
        Some(f) => {
            let t = TABLE[f as usize];
            look(r, &TOKEN_LEN[t], &TOKEN[t]).map(|i| (i / 4, i % 4))?
        }
    };
    let long = if full.is_none() { 4 } else { 16 - from };
    if n == 0 {
        return Some(0);
    }
    if n > long || ones > n {
        return None;
    }
    let mut all = [0i32; 16];
    let mut room = (n > 10 && ones < 3) as u32;
    for (k, v) in all[..n].iter_mut().enumerate() {
        if k < ones {
            *v = 1 - 2 * r.get(1) as i32;
            continue;
        }
        let zeros = r.zeros().filter(|z| *z < 20)?;
        let mut code = zeros.min(15) << room;
        code += r.get(match zeros {
            14 if room == 0 => 4,
            0..=14 => room,
            _ => zeros - 3,
        });
        if zeros >= 15 && room == 0 {
            code += 15;
        }
        if zeros >= 16 {
            code += (1 << (zeros - 3)) - 4096;
        }
        if k == ones && ones < 3 {
            code += 2;
        }
        *v = if code & 1 == 0 { (code as i32 + 2) >> 1 } else { -((code as i32 + 1) >> 1) };
        room = room.max(1);
        if v.unsigned_abs() > 3 << (room - 1) && room < 6 {
            room += 1;
        }
    }
    let mut zeros = match full {
        _ if n == long => 0,
        None => look(r, DC_ZEROS_LEN[n - 1], DC_ZEROS[n - 1])?,
        Some(_) => look(r, ZEROS_LEN[n - 1], ZEROS[n - 1])?,
    };
    let mut at = n - 1 + zeros;
    for (k, v) in all[..n].iter().enumerate() {
        let to = if full.is_none() { at } else { *ZIGZAG.get(at + from)? as usize };
        b[to] = *v;
        if k + 1 < n {
            let run = if zeros > 0 { look(r, RUN_LEN[zeros.min(7) - 1], RUN[zeros.min(7) - 1])? } else { 0 };
            zeros = zeros.checked_sub(run)?;
            at -= run + 1;
        }
    }
    Some(n as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    /// Pictures with letters, blends and noise that move and change.
    fn film(n: usize) -> Vec<Vec<u8>> {
        let (w, h) = (150, 90);
        let mut e = Encoder::new(w, h, 20);
        let mut out = Vec::new();
        for t in 0..n {
            let px: Vec<u32> = (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w, i / w + t * 2 % 20);
                    match (x / 40, (x * 7 + y * 13) % 11) {
                        (0, 0..=3) => 0xFF10_2030,
                        (1, _) => 0xFF00_0000 | ((x * 3) as u32 * 0x1_0100) | y as u32,
                        (2, k) if t > 3 => (k * k * 771 * (y + t)) as u32,
                        _ => 0xFFF0_F0F0,
                    }
                })
                .collect();
            let mut p = Planes::new(160, 96);
            p.fill(&px, w, h);
            let (d, key) = e.encode(p, t == 5);
            assert_eq!(key, t == 0 || t == 5);
            let d = crate::nal::packed(&d, false);
            out.push(d);
        }
        let mut back = Decoder::new(w, h);
        let last = out.iter().map(|d| back.decode(d).unwrap().clone()).last().unwrap();
        assert!(last.p == e.seen().p);
        out
    }

    #[test]
    fn broken_films_do_no_harm() {
        static FALLS: AtomicU32 = AtomicU32::new(0);
        let d = film(8);
        let old = std::panic::take_hook();
        std::panic::set_hook(Box::new(|i| {
            FALLS.fetch_add(1, Relaxed);
            eprintln!("{i}");
        }));
        let mut seed = 1u32;
        let mut any = |n: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as usize % n
        };
        for _ in 0..3000 {
            let mut dec = Decoder::new(150, 90);
            dec.decode(&d[0]);
            let mut bad = d[1 + any(7)].clone();
            for _ in 0..1 + any(4) {
                let at = any(bad.len());
                bad[at] = any(256) as u8;
            }
            if any(4) == 0 {
                bad.truncate(any(bad.len()));
            }
            dec.decode(&bad);
        }
        std::panic::set_hook(old);
        assert_eq!(FALLS.load(Relaxed), 0);
    }
}
