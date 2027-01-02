//! Sound without loss: a small FLAC, for systems that come without any encoder for sound.
//! Two channels, 16 bits.

use crate::bits::{Bits, Reader};

pub const BLOCK: usize = 4096;

/// What a player has to know first.
pub fn setup(rate: u32) -> Vec<u8> {
    let mut b = Bits::default();
    b.put(BLOCK as u32, 16);
    b.put(BLOCK as u32, 16);
    b.put(0, 24);
    b.put(0, 24);
    b.put(rate, 20);
    b.put(1, 3);
    b.put(15, 5);
    // How long it is, and a sum over it: not known.
    b.put(0, 4);
    b.put(0, 32);
    b.out.resize(34, 0);
    b.out
}

fn check(d: &[u8], wide: u32, poly: u32) -> u32 {
    d.iter().fold(0, |mut c, b| {
        c ^= (*b as u32) << (wide - 8);
        for _ in 0..8 {
            c = if c >> (wide - 1) & 1 == 1 { c << 1 ^ poly } else { c << 1 };
        }
        c & ((1 << wide) - 1)
    })
}

/// A block of sound, left and right taking turns; the last one may be shorter.
pub fn encode(s: &[i16], rate: u32, number: u32) -> Vec<u8> {
    let n = s.len() / 2;
    let side = |f: &dyn Fn(i32, i32) -> i32| -> Vec<i32> { s.as_chunks::<2>().0.iter().map(|p| f(p[0] as i32, p[1] as i32)).collect() };
    let all = [side(&|l, _| l), side(&|_, r| r), side(&|l, r| l - r), side(&|l, r| (l + r) >> 1)];
    let plans: [Plan; 4] = std::array::from_fn(|i| plan(&all[i], if i == 2 { 17 } else { 16 }));
    // Both as they are, or one of them with the difference, or the middle with it.
    let ways = [(1, 0, 1), (8, 0, 2), (9, 2, 1), (10, 3, 2)];
    let (code, a, b) = ways.into_iter().min_by_key(|w| plans[w.1].cost + plans[w.2].cost).unwrap_or(ways[0]);
    let mut o = Bits::default();
    o.put(0xFFF8, 16);
    o.put(7, 4);
    o.put(if rate == 48000 { 10 } else { 9 }, 4);
    o.put(code, 4);
    o.put(0b1000, 4);
    // The number of the block, written like a letter in UTF-8.
    let mut t = [0; 4];
    match number {
        0..0x80 => o.put(number, 8),
        _ => {
            let k = if number < 0x800 {
                1
            } else if number < 0x1_0000 {
                2
            } else {
                3
            };
            (0..k).for_each(|i| t[i] = 0x80 | (number >> (6 * i) & 63) as u8);
            t[k] = (0xFF00u32 >> (k + 1)) as u8 | (number >> (6 * k)) as u8;
            (0..=k).rev().for_each(|i| o.put(t[i] as u32, 8));
        }
    }
    o.put(n as u32 - 1, 16);
    let c = check(&o.out, 8, 0x107);
    o.put(c, 8);
    for i in [a, b] {
        channel(&mut o, &all[i], &plans[i], if i == 2 { 17 } else { 16 });
    }
    let mut out = o.pad();
    let c = check(&out, 16, 0x1_8005);
    out.extend((c as u16).to_be_bytes());
    out
}

struct Plan {
    order: usize,
    /// How small numbers are written, for each of 2^parts parts.
    parts: u32,
    small: Vec<u32>,
    rest: Vec<i32>,
    cost: u64,
}

fn zig(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}

fn plan(c: &[i32], wide: u64) -> Plan {
    // What is left when each moment is guessed from up to four before it.
    let mut rest = c.to_vec();
    let mut best: Option<(u64, usize, Vec<i32>)> = None;
    for order in 0..=4.min(c.len().saturating_sub(1)) {
        if order > 0 {
            (order..c.len()).rev().for_each(|i| rest[i] -= rest[i - 1]);
        }
        let sum: u64 = rest[order.max(4).min(rest.len())..].iter().map(|v| v.unsigned_abs() as u64).sum();
        if best.as_ref().is_none_or(|b| sum < b.0) {
            best = Some((sum, order, rest.clone()));
        }
    }
    let (_, order, rest) = best.unwrap_or_default();
    let mut out = Plan { order, parts: 0, small: Vec::new(), rest, cost: c.len() as u64 * wide };
    for parts in 0..=4u32 {
        if !c.len().is_multiple_of(1 << parts) || c.len() >> parts <= 4 {
            break;
        }
        let long = c.len() >> parts;
        let (mut cost, mut small) = (0, Vec::new());
        for p in 0..1 << parts {
            let d = &out.rest[if p == 0 { order } else { p * long }..(p + 1) * long];
            let k = |k: u32| d.iter().map(|v| (zig(*v) >> k) as u64 + 1 + k as u64).sum::<u64>();
            let mean = d.iter().map(|v| zig(*v) as u64).sum::<u64>() / d.len().max(1) as u64;
            let near = (64 - mean.leading_zeros()).min(14);
            let (bits, k) = (near.saturating_sub(2)..=near).map(|n| (k(n), n)).min().unwrap_or((0, 0));
            cost += bits + 4;
            small.push(k);
        }
        if cost < out.cost {
            (out.cost, out.parts, out.small) = (cost, parts, small);
        }
    }
    out
}

fn channel(o: &mut Bits, c: &[i32], p: &Plan, wide: u32) {
    let put = |o: &mut Bits, v: i32| o.put(v as u32 & ((1 << wide) - 1), wide);
    if c.iter().all(|v| *v == c[0]) {
        o.put(0, 8);
        return put(o, c[0]);
    }
    if p.small.is_empty() {
        o.put(2, 8);
        return c.iter().for_each(|v| put(o, *v));
    }
    o.put((8 + p.order as u32) << 1, 8);
    c[..p.order].iter().for_each(|v| put(o, *v));
    o.put(0, 2);
    o.put(p.parts, 4);
    let long = c.len() >> p.parts;
    for (i, k) in p.small.iter().enumerate() {
        o.put(*k, 4);
        for v in &p.rest[if i == 0 { p.order } else { i * long }..(i + 1) * long] {
            let v = zig(*v);
            let mut ones = v >> k;
            while ones > 31 {
                o.put(0, 32);
                ones -= 32;
            }
            o.put(1, ones + 1);
            o.put(v & ((1 << k) - 1), *k);
        }
    }
}

/// A block that `encode` made.
pub fn decode(d: &[u8]) -> Option<Vec<i16>> {
    let mut r = Reader::new(d);
    if r.get(16) != 0xFFF8 {
        return None;
    }
    r.get(8);
    let code = r.get(4);
    r.get(4);
    let first = r.get(8);
    (1..(!(first << 24)).leading_zeros()).for_each(|_| _ = r.get(8));
    let n = r.get(16) as usize + 1;
    r.get(8);
    let mut c = [Vec::new(), Vec::new()];
    for (i, c) in c.iter_mut().enumerate() {
        let wide = if (code, i) == (8, 1) || (code, i) == (9, 0) || (code, i) == (10, 1) { 17 } else { 16 };
        let signed = |r: &mut Reader| (r.get(wide) << (32 - wide)) as i32 >> (32 - wide);
        let kind = r.get(8) >> 1;
        match kind {
            0 => *c = vec![signed(&mut r); n],
            1 => *c = (0..n).map(|_| signed(&mut r)).collect(),
            8..=12 => {
                let order = kind as usize - 8;
                *c = (0..order.min(n)).map(|_| signed(&mut r)).collect();
                // Back to differences of differences, as the encoder left them.
                r.get(2);
                let parts = r.get(4);
                for p in 0..1usize << parts {
                    let k = r.get(4);
                    for _ in if p == 0 { order } else { 0 }..n >> parts {
                        let v = r.zeros()? << k | r.get(k);
                        let v = (v >> 1) as i32 ^ -((v & 1) as i32);
                        let b = |i: usize| c[c.len() - i];
                        c.push(
                            v + match order {
                                0 => 0,
                                1 => b(1),
                                2 => 2 * b(1) - b(2),
                                3 => 3 * b(1) - 3 * b(2) + b(3),
                                _ => 4 * b(1) - 6 * b(2) + 4 * b(3) - b(4),
                            },
                        );
                    }
                }
            }
            _ => return None,
        }
    }
    let [a, b] = c;
    Some(
        a.into_iter()
            .zip(b)
            .flat_map(|(a, b)| match code {
                8 => [a, a - b],
                9 => [a + b, b],
                10 => {
                    let m = a << 1 | (b & 1);
                    [(m + b) >> 1, (m - b) >> 1]
                }
                _ => [a, b],
            })
            .map(|v| v as i16)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_comes_back_whole() {
        let mut seed = 7u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as i16
        };
        let tone = |f: f32, loud: f32| (0..BLOCK * 2).map(|i| (((i / 2) as f32 * f).sin() * loud) as i16).collect::<Vec<_>>();
        let mut odd = tone(0.3, 200.0);
        odd.iter_mut().step_by(3).for_each(|v| *v = v.wrapping_add(noise() / 64));
        let loud = [i16::MIN, i16::MAX].repeat(BLOCK);
        for (i, s) in [
            vec![0; BLOCK * 2],
            tone(0.01, 9000.0),
            (0..BLOCK * 2).map(|_| noise()).collect(),
            odd,
            loud,
            tone(0.2, 30000.0)[..2 * 333].to_vec(),
            vec![5, -9],
        ]
        .iter()
        .enumerate()
        {
            let d = encode(s, 48000, i as u32 * 700);
            assert!(d.len() <= s.len() * 2 + 40, "{i}: {}", d.len());
            assert!(decode(&d).as_ref() == Some(s), "{i}");
        }
    }
}
