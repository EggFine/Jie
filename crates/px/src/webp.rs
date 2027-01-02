//! Lossless WebP. Screenshots come out a good deal smaller than as PNG.
//!
//! Written from the format's published description: bits are packed from the
//! least significant end, pixels are predicted from their neighbours, runs seen
//! before are copied, and what is left is Huffman coded.

use crate::codec::{Result, rgba};
use crate::image::Image;

struct Bits {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    fn put(&mut self, v: u32, n: u32) {
        self.acc |= (v as u64) << self.n;
        self.n += n;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    fn end(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

/// Lengths of a Huffman code over `freq`, none longer than `max`.
fn lengths(freq: &[u32], max: u32) -> Vec<u8> {
    let used: Vec<usize> = (0..freq.len()).filter(|&i| freq[i] > 0).collect();
    let mut len = vec![0u8; freq.len()];
    if used.len() <= 1 {
        if let Some(&i) = used.first() {
            len[i] = 1;
        }
        return len;
    }
    let mut floor = 1;
    loop {
        // Two queues: leaves by weight, and the nodes made from them.
        let mut leaves: Vec<(u32, usize)> = used.iter().map(|&i| (freq[i].max(floor), i)).collect();
        crate::order(&mut leaves, |l| l.0 as i64);
        let n = leaves.len();
        let mut weight: Vec<u64> = leaves.iter().map(|l| l.0 as u64).collect();
        let mut parent = vec![0usize; 2 * n - 1];
        let (mut a, mut b) = (0, n);
        for node in n..2 * n - 1 {
            let mut take = || {
                if a < n && (b >= node || weight[a] <= weight[b]) {
                    a += 1;
                    a - 1
                } else {
                    b += 1;
                    b - 1
                }
            };
            let (x, y) = (take(), take());
            parent[x] = node;
            parent[y] = node;
            weight.push(weight[x] + weight[y]);
        }
        let mut depth = vec![0u32; 2 * n - 1];
        for i in (0..2 * n - 2).rev() {
            depth[i] = depth[parent[i]] + 1;
        }
        if depth[..n].iter().all(|d| *d <= max) {
            for (l, d) in leaves.iter().zip(&depth) {
                len[l.1] = *d as u8;
            }
            return len;
        }
        // Rare symbols counted as less rare make the tree flatter.
        floor *= 2;
    }
}

/// Canonical codes for these lengths, turned round as the format wants them.
fn codes(len: &[u8]) -> Vec<u16> {
    let mut count = [0u32; 17];
    for &l in len {
        count[l as usize] += (l > 0) as u32;
    }
    let mut next = [0u32; 17];
    for i in 1..16 {
        next[i + 1] = (next[i] + count[i]) << 1;
    }
    len.iter()
        .map(|&l| {
            if l == 0 {
                return 0;
            }
            let c = next[l as usize];
            next[l as usize] += 1;
            ((c as u16).reverse_bits()) >> (16 - l)
        })
        .collect()
}

struct Code {
    len: Vec<u8>,
    bits: Vec<u16>,
    /// A single symbol takes no bits at all.
    lone: bool,
}

impl Code {
    fn write(freq: &[u32], w: &mut Bits) -> Code {
        let used: Vec<usize> = (0..freq.len()).filter(|&i| freq[i] > 0).collect();
        if used.len() <= 2 && used.iter().all(|&i| i < 256) {
            // The short form names one or two symbols.
            let (a, b) = (used.first().copied().unwrap_or(0), used.get(1).copied());
            w.put(1, 1);
            w.put(b.is_some() as u32, 1);
            w.put((a > 1) as u32, 1);
            w.put(a as u32, if a > 1 { 8 } else { 1 });
            let mut len = vec![0u8; freq.len()];
            if let Some(b) = b {
                w.put(b as u32, 8);
                (len[a], len[b]) = (1, 1);
            }
            let bits = codes(&len);
            return Code { len, bits, lone: b.is_none() };
        }
        let len = lengths(freq, 15);
        // The lengths themselves, with runs of zeros and repeats folded up.
        let mut runs: Vec<(u8, u8, u8)> = Vec::new();
        let (mut i, mut last) = (0, 8u8);
        while i < len.len() {
            let v = len[i];
            let n = len[i..].iter().take_while(|l| **l == v).count();
            i += n;
            let mut left = n;
            if v == 0 {
                while left >= 11 {
                    let k = left.min(138);
                    runs.push((18, (k - 11) as u8, 7));
                    left -= k;
                }
                if left >= 3 {
                    runs.push((17, (left - 3) as u8, 3));
                    left = 0;
                }
                runs.extend(std::iter::repeat_n((0, 0, 0), left));
            } else {
                if v != last {
                    runs.push((v, 0, 0));
                    left -= 1;
                    last = v;
                }
                while left >= 3 {
                    let k = left.min(6);
                    runs.push((16, (k - 3) as u8, 2));
                    left -= k;
                }
                runs.extend(std::iter::repeat_n((v, 0, 0), left));
            }
        }
        let mut f = [0u32; 19];
        runs.iter().for_each(|r| f[r.0 as usize] += 1);
        let ll = lengths(&f, 7);
        let lb = codes(&ll);
        const ORDER: [usize; 19] = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        let n = ORDER.iter().rposition(|&i| ll[i] > 0).unwrap_or(0).max(3) + 1;
        w.put(0, 1);
        w.put(n as u32 - 4, 4);
        ORDER[..n].iter().for_each(|&i| w.put(ll[i] as u32, 3));
        w.put(0, 1);
        let lone = f.iter().filter(|v| **v > 0).count() == 1;
        for (s, extra, bits) in runs {
            if !lone {
                w.put(lb[s as usize] as u32, ll[s as usize] as u32);
            }
            w.put(extra as u32, bits as u32);
        }
        Code { bits: codes(&len), len, lone: false }
    }

    fn put(&self, s: usize, w: &mut Bits) {
        if !self.lone {
            w.put(self.bits[s] as u32, self.len[s] as u32);
        }
    }
}

/// A length or distance as a symbol with some bits after it.
fn prefix(v: u32) -> (usize, u32, u32) {
    let v = v - 1;
    if v < 4 {
        return (v as usize, 0, 0);
    }
    let high = 31 - v.leading_zeros();
    let half = (v >> (high - 1)) & 1;
    let extra = high - 1;
    ((2 * high + half) as usize, v & ((1 << extra) - 1), extra)
}

/// Near pixels have short names: these are (right, up) steps in order of their number.
#[rustfmt::skip]
const NEAR: [(i8, i8); 120] = [
    (0,1),(1,0),(1,1),(-1,1),(0,2),(2,0),(1,2),(-1,2),(2,1),(-2,1),(2,2),(-2,2),(0,3),(3,0),(1,3),(-1,3),(3,1),(-3,1),(2,3),(-2,3),
    (3,2),(-3,2),(0,4),(4,0),(1,4),(-1,4),(4,1),(-4,1),(3,3),(-3,3),(2,4),(-2,4),(4,2),(-4,2),(0,5),(3,4),(-3,4),(4,3),(-4,3),(5,0),
    (1,5),(-1,5),(5,1),(-5,1),(2,5),(-2,5),(5,2),(-5,2),(4,4),(-4,4),(3,5),(-3,5),(5,3),(-5,3),(0,6),(6,0),(1,6),(-1,6),(6,1),(-6,1),
    (2,6),(-2,6),(6,2),(-6,2),(4,5),(-4,5),(5,4),(-5,4),(3,6),(-3,6),(6,3),(-6,3),(0,7),(7,0),(1,7),(-1,7),(5,5),(-5,5),(7,1),(-7,1),
    (4,6),(-4,6),(6,4),(-6,4),(2,7),(-2,7),(7,2),(-7,2),(3,7),(-3,7),(7,3),(-7,3),(5,6),(-5,6),(6,5),(-6,5),(8,0),(4,7),(-4,7),(7,4),
    (-7,4),(8,1),(8,2),(6,6),(-6,6),(8,3),(5,7),(-5,7),(7,5),(-7,5),(8,4),(6,7),(-6,7),(7,6),(-7,6),(8,5),(7,7),(-7,7),(8,6),(8,7),
];

enum Step {
    Pixel(u32),
    Copy { len: u32, name: u32 },
}

/// Find what has been seen before.
fn steps(px: &[u32], w: usize) -> Vec<Step> {
    const HASH: u32 = 16;
    const LONG: usize = 4096;
    let hash = |i: usize| (px[i].wrapping_mul(0x9E3779B1) ^ px[i + 1].wrapping_mul(0x85EBCA77)).wrapping_mul(0x2C1B3C6D) >> (32 - HASH);
    let mut head = vec![u32::MAX; 1 << HASH];
    let mut prev = vec![u32::MAX; px.len()];
    // Distances by name.
    let name = |d: usize| -> u32 {
        let (dy, dx) = (d / w, d % w);
        let at = |x: i32, y: i32| NEAR.iter().position(|n| (n.0 as i32, n.1 as i32) == (x, y)).map(|i| i as u32 + 1);
        let near = if dx <= 8 { at(dx as i32, dy as i32) } else { None };
        let near = near.or_else(|| if w - dx <= 7 { at(dx as i32 - w as i32, dy as i32 + 1) } else { None });
        near.unwrap_or(d as u32 + 120)
    };
    let run = |a: usize, b: usize| {
        let max = (px.len() - b).min(LONG);
        px[a..a + max].iter().zip(&px[b..b + max]).take_while(|(x, y)| x == y).count()
    };
    let find = |head: &[u32], prev: &[u32], i: usize| {
        let (mut best, mut from) = (0, 0);
        if i + 1 >= px.len() {
            return (0, 0);
        }
        // The pixel before and the row above first: they are cheapest to name.
        for d in [1, w] {
            if i >= d {
                let n = run(i - d, i);
                if n > best {
                    (best, from) = (n, d);
                }
            }
        }
        let mut c = head[hash(i) as usize];
        for _ in 0..24 {
            if c == u32::MAX || best >= LONG || i - c as usize > (1 << 20) - 121 {
                break;
            }
            let j = c as usize;
            if best == 0 || px.get(j + best) == px.get(i + best) {
                let n = run(j, i);
                // A far name costs more than a pixel or two.
                if n > best + 2 {
                    (best, from) = (n, i - j);
                }
            }
            c = prev[j];
        }
        (best, from)
    };
    let mut out = Vec::new();
    let mut i = 0;
    let mut ahead: Option<(usize, usize)> = None;
    while i < px.len() {
        let (n, d) = ahead.take().unwrap_or_else(|| find(&head, &prev, i));
        let learn = |head: &mut Vec<u32>, prev: &mut Vec<u32>, i: usize| {
            if i + 1 < px.len() {
                let h = hash(i) as usize;
                prev[i] = head[h];
                head[h] = i as u32;
            }
        };
        learn(&mut head, &mut prev, i);
        let worth = if d == 1 || d == w { 2 } else { 3 };
        if n >= worth {
            // One pixel later there may be a longer one.
            if n < 32 {
                let next = find(&head, &prev, i + 1);
                if next.0 > n + 1 {
                    out.push(Step::Pixel(px[i]));
                    ahead = Some(next);
                    i += 1;
                    continue;
                }
            }
            out.push(Step::Copy { len: n as u32, name: name(d) });
            // A long run is the same over and over: a few entries stand for it.
            let every = if n > 256 { 8 } else { 1 };
            for j in (i + 1..i + n).step_by(every) {
                learn(&mut head, &mut prev, j);
            }
            i += n;
        } else {
            out.push(Step::Pixel(px[i]));
            i += 1;
        }
    }
    out
}

fn write_image(px: &[u32], w: usize, top: bool, b: &mut Bits) {
    // No colour cache, and for the picture itself no separate codes by region.
    b.put(0, 1);
    if top {
        b.put(0, 1);
    }
    let all = steps(px, w);
    let mut f = [vec![0u32; 280], vec![0u32; 256], vec![0u32; 256], vec![0u32; 256], vec![0u32; 40]];
    for s in &all {
        match *s {
            Step::Pixel(p) => {
                f[0][(p >> 8 & 255) as usize] += 1;
                f[1][(p >> 16 & 255) as usize] += 1;
                f[2][(p & 255) as usize] += 1;
                f[3][(p >> 24) as usize] += 1;
            }
            Step::Copy { len, name } => {
                f[0][256 + prefix(len).0] += 1;
                f[4][prefix(name).0] += 1;
            }
        }
    }
    let c: Vec<Code> = f.iter().map(|f| Code::write(f, b)).collect();
    for s in all {
        match s {
            Step::Pixel(p) => {
                c[0].put((p >> 8 & 255) as usize, b);
                c[1].put((p >> 16 & 255) as usize, b);
                c[2].put((p & 255) as usize, b);
                c[3].put((p >> 24) as usize, b);
            }
            Step::Copy { len, name } => {
                for (code, v, base) in [(&c[0], len, 256), (&c[4], name, 0)] {
                    let (s, extra, n) = prefix(v);
                    code.put(base + s, b);
                    b.put(extra, n);
                }
            }
        }
    }
}

const ADD: u32 = 0x00FF00FF;

fn sub(a: u32, b: u32) -> u32 {
    let ag = (a | 0x00FF00FF).wrapping_sub(b & 0xFF00FF00) & 0xFF00FF00;
    let rb = ((a & ADD) | 0xFF00FF00).wrapping_sub(b & ADD) & ADD;
    ag | rb
}

fn avg(a: u32, b: u32) -> u32 {
    (((a ^ b) & 0xFEFEFEFE) >> 1).wrapping_add(a & b)
}

fn bytes(p: u32) -> [i32; 4] {
    p.to_le_bytes().map(|b| b as i32)
}

fn predict(mode: u32, l: u32, t: u32, tr: u32, tl: u32) -> u32 {
    let join = |f: &dyn Fn(usize) -> i32| u32::from_le_bytes(std::array::from_fn(|i| f(i).clamp(0, 255) as u8));
    match mode {
        0 => 0xFF000000,
        1 => l,
        2 => t,
        3 => tr,
        4 => tl,
        5 => avg(avg(l, tr), t),
        6 => avg(l, tl),
        7 => avg(l, t),
        8 => avg(tl, t),
        9 => avg(t, tr),
        10 => avg(avg(l, tl), avg(t, tr)),
        11 => {
            let (bl, bt, bq) = (bytes(l), bytes(t), bytes(tl));
            let d = |a: [i32; 4]| (0..4).map(|i| (a[i] - bq[i]).abs()).sum::<i32>();
            // Distance of the guess l + t - tl to either side.
            if d(bt) < d(bl) { l } else { t }
        }
        12 => {
            let (bl, bt, bq) = (bytes(l), bytes(t), bytes(tl));
            join(&|i| bl[i] + bt[i] - bq[i])
        }
        _ => {
            let (a, bq) = (bytes(avg(l, t)), bytes(tl));
            join(&|i| a[i] + (a[i] - bq[i]) / 2)
        }
    }
}

pub fn encode(img: &Image) -> Result<Vec<u8>> {
    if img.w > 16383 || img.h > 16383 {
        return Err("WebP cannot hold an image this large; use PNG".into());
    }
    let (w, h) = (img.w as usize, img.h as usize);
    let raw = rgba(img);
    let mut px: Vec<u32> = raw.as_chunks::<4>().0.iter().map(|c| u32::from_be_bytes([c[3], c[0], c[1], c[2]])).collect();
    let alpha = px.iter().any(|p| p >> 24 != 255);
    let mut b = Bits { out: vec![0x2F], acc: 0, n: 0 };
    b.put(w as u32 - 1, 14);
    b.put(h as u32 - 1, 14);
    b.put(alpha as u32, 1);
    b.put(0, 3);

    let mut colors = px.clone();
    colors.sort_unstable();
    colors.dedup();
    if colors.len() <= 256 {
        // Few colours: numbers in their place, several to a pixel when there are very few.
        b.put(1, 1);
        b.put(3, 2);
        b.put(colors.len() as u32 - 1, 8);
        let steps: Vec<u32> = (0..colors.len()).map(|i| if i == 0 { colors[0] } else { sub(colors[i], colors[i - 1]) }).collect();
        write_image(&steps, steps.len(), false, &mut b);
        let bits = match colors.len() {
            0..=2 => 3,
            3..=4 => 2,
            5..=16 => 1,
            _ => 0,
        };
        let each = 8 >> bits;
        let mut small = Vec::with_capacity(w.div_ceil(1 << bits) * h);
        let (mut last, mut n) = (colors[0], 0);
        for row in px.chunks_exact(w) {
            for group in row.chunks(1 << bits) {
                let mut g = 0;
                for (i, p) in group.iter().enumerate() {
                    if *p != last {
                        last = *p;
                        n = colors.binary_search(p).unwrap_or(0) as u32;
                    }
                    g |= n << (i * each);
                }
                small.push(0xFF000000 | g << 8);
            }
        }
        b.put(0, 1);
        write_image(&small, w.div_ceil(1 << bits), true, &mut b);
    } else {
        // Green moves with red and blue.
        b.put(1, 1);
        b.put(2, 2);
        for p in &mut px {
            let g = *p >> 8 & 255;
            *p = sub(*p, g << 16 | g);
        }
        const BITS: usize = 4;
        let (bw, bh) = (w.div_ceil(1 << BITS), h.div_ceil(1 << BITS));
        let guess = |mode: u32, x: usize, y: usize| {
            let i = y * w + x;
            match (x, y) {
                (0, 0) => 0xFF000000,
                (_, 0) => px[i - 1],
                (0, _) => px[i - w],
                // The pixel above and to the right of the last one is the first of its own row.
                _ => predict(mode, px[i - 1], px[i - w], px[i - w + 1], px[i - w - 1]),
            }
        };
        let cost = |d: u32| d.to_le_bytes().iter().map(|b| (*b as i8).unsigned_abs() as u32).sum::<u32>();
        let mut modes = vec![0xFF000000u32; bw * bh];
        for by in 0..bh {
            for bx in 0..bw {
                let (mut best, mut least) = (1, u32::MAX);
                for m in [1, 2, 11, 12, 7, 4, 3, 5, 10, 13, 0] {
                    let mut sum = 0;
                    'block: for y in (by << BITS..((by + 1) << BITS).min(h)).step_by(2) {
                        for x in (bx << BITS)..((bx + 1) << BITS).min(w) {
                            sum += cost(sub(px[y * w + x], guess(m, x, y)));
                        }
                        if sum >= least {
                            break 'block;
                        }
                    }
                    if sum < least {
                        (best, least) = (m, sum);
                    }
                }
                modes[by * bw + bx] |= best << 8;
            }
        }
        let rest: Vec<u32> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| sub(px[y * w + x], guess(modes[(y >> BITS) * bw + (x >> BITS)] >> 8 & 15, x, y)))
            .collect();
        b.put(1, 1);
        b.put(0, 2);
        b.put(BITS as u32 - 2, 3);
        write_image(&modes, bw, false, &mut b);
        b.put(0, 1);
        write_image(&rest, w, true, &mut b);
    }
    let data = b.end();
    let odd = data.len() % 2;
    let mut out = Vec::with_capacity(data.len() + 21);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((data.len() + odd + 12) as u32).to_le_bytes());
    out.extend_from_slice(b"WEBPVP8L");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    out.extend(std::iter::repeat_n(0, odd));
    Ok(out)
}
