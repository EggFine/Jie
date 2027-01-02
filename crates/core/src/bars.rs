//! Bar codes: the ones on goods (EAN, UPC) and the ones on parcels (Code 128).

use crate::geom::{Rect, rect};
use crate::image::{Image, luma};

/// Every bar code in the picture, lying or standing.
pub fn read_bars(img: &Image) -> Vec<(Rect, String)> {
    let mut out = across(img);
    if out.is_empty() {
        let turned = img.rotate_cw();
        // Back to where it stood: x was the distance from the bottom.
        out = across(&turned).into_iter().map(|(r, s)| (rect(r.y, img.h - r.right(), r.h, r.w), s)).collect();
    }
    out
}

fn across(img: &Image) -> Vec<(Rect, String)> {
    struct Hit {
        r: Rect,
        text: String,
        rows: u32,
    }
    let mut hits: Vec<Hit> = Vec::new();
    let step = (img.h / 300).max(2);
    for y in (step / 2..img.h).step_by(step as usize) {
        let runs = runs(img.row(y));
        for (x0, x1, text) in scan(&runs) {
            let r = rect(x0, y, x1 - x0, 1);
            match hits.iter_mut().find(|h| h.text == text && h.r.x < x1 && x0 < h.r.right()) {
                Some(h) => {
                    h.r = h.r.union(&r);
                    h.rows += 1;
                }
                None => hits.push(Hit { r, text, rows: 1 }),
            }
        }
    }
    // One row can read anything into a page of text; several that agree do not.
    hits.retain(|h| h.rows >= 3);
    hits.sort_by_key(|h| std::cmp::Reverse(h.rows));
    let mut out: Vec<(Rect, String)> = Vec::new();
    for h in hits {
        if !out.iter().any(|o| o.0.intersects(&h.r)) {
            out.push((h.r, h.text));
        }
    }
    out
}

/// Widths of the light and dark stretches of a row, light first.
fn runs(row: &[u32]) -> Vec<i32> {
    let l: Vec<u32> = row.iter().map(|p| luma(*p)).collect();
    let mut out = vec![0];
    let mut dark = false;
    let reach = 48;
    // The middle between the lightest and the darkest nearby.
    let (mut lo, mut hi) = (255, 0);
    for (i, &v) in l.iter().enumerate() {
        if i % 16 == 0 {
            let near = &l[i.saturating_sub(reach)..(i + reach).min(l.len())];
            (lo, hi) = near.iter().fold((255, 0), |a, &v| (a.0.min(v), a.1.max(v)));
        }
        let d = hi - lo > 60 && v < (hi + lo) / 2;
        if d != dark {
            out.push(0);
            dark = d;
        }
        *out.last_mut().unwrap() += 1;
    }
    out
}

fn scan(runs: &[i32]) -> Vec<(i32, i32, String)> {
    let mut out = Vec::new();
    let mut x = 0;
    for i in 1..runs.len() {
        x += runs[i - 1];
        // Dark stretches have odd numbers. Before the first bar it is light for a while.
        if i % 2 == 0 || runs[i - 1] < runs[i] * 4 {
            continue;
        }
        let rest = &runs[i..];
        if let Some((n, text)) = ean(rest).or_else(|| code128(rest)) {
            out.push((x, x + rest[..n].iter().sum::<i32>(), text));
        }
    }
    if out.is_empty() {
        // Upside down.
        let back: Vec<i32> = if runs.len() % 2 == 1 { runs.iter().rev().copied().collect() } else { runs.iter().rev().skip(1).copied().collect() };
        let all: i32 = runs.iter().sum();
        let off = if runs.len() % 2 == 1 { 0 } else { runs[runs.len() - 1] };
        let mut x = off;
        for i in 1..back.len() {
            x += back[i - 1];
            if i % 2 == 0 || back[i - 1] < back[i] * 4 {
                continue;
            }
            if let Some((n, text)) = ean(&back[i..]).or_else(|| code128(&back[i..])) {
                out.push((all - x - back[i..i + n].iter().sum::<i32>(), all - x, text));
            }
        }
    }
    out
}

/// The pattern these widths are nearest to. `total` is its length in modules.
fn nearest<const N: usize>(w: &[i32], total: i32, all: impl Iterator<Item = [u8; N]>) -> Option<usize> {
    let sum: i32 = w[..N].iter().sum();
    if sum < total {
        return None;
    }
    let unit = sum as f32 / total as f32;
    let off = |p: &[u8; N]| p.iter().zip(w).map(|(p, w)| (*w as f32 / unit - *p as f32).abs()).fold(0.0, f32::max);
    let (i, d) = all.enumerate().map(|(i, p)| (i, off(&p))).min_by(|a, b| a.1.total_cmp(&b.1))?;
    (d < 0.62).then_some(i)
}

/// Widths of the ten digits; the other two sets are these mirrored or inverted.
const DIGITS: [[u8; 4]; 10] =
    [[3, 2, 1, 1], [2, 2, 2, 1], [2, 1, 2, 2], [1, 4, 1, 1], [1, 1, 3, 2], [1, 2, 3, 1], [1, 1, 1, 4], [1, 3, 1, 2], [1, 2, 1, 3], [3, 1, 1, 2]];
/// Which set each of the first six uses tells the digit before them.
const FIRST: [u8; 10] = [0b000000, 0b001011, 0b001101, 0b001110, 0b010011, 0b011001, 0b011100, 0b010101, 0b010110, 0b011010];

fn ean(r: &[i32]) -> Option<(usize, String)> {
    let even = |w: &[i32], unit: f32| w.iter().all(|w| (*w as f32 / unit - 1.0).abs() < 0.7);
    for (half, modules) in [(6usize, 95), (4, 67)] {
        let n = 3 + half * 8 + 5 + 3;
        if r.len() < n {
            continue;
        }
        let unit = r[..n].iter().sum::<i32>() as f32 / modules as f32;
        if unit < 0.9 || !even(&r[..3], unit) || !even(&r[3 + half * 4..8 + half * 4], unit) || !even(&r[n - 3..n], unit) {
            continue;
        }
        let digit = |at: usize| {
            let w = &r[at..at + 4];
            let plain = nearest(w, 7, DIGITS.into_iter());
            let mirrored = || {
                nearest(
                    w,
                    7,
                    DIGITS.into_iter().map(|mut d| {
                        d.reverse();
                        d
                    }),
                )
            };
            // Both may be near: the better one counts.
            let miss = |p: [u8; 4]| p.iter().zip(w).map(|(p, w)| (*w as f32 / unit - *p as f32).powi(2)).sum::<f32>();
            let back = |i: usize| {
                let mut d = DIGITS[i];
                d.reverse();
                d
            };
            match (plain, mirrored()) {
                (Some(a), Some(b)) if miss(back(b)) < miss(DIGITS[a]) => Some((b, true)),
                (Some(a), _) => Some((a, false)),
                (None, b) => b.map(|b| (b, true)),
            }
        };
        let mut d: Vec<u32> = Vec::new();
        let mut set = 0u8;
        let mut good = true;
        for k in 0..2 * half {
            let at = 3 + k * 4 + if k >= half { 5 } else { 0 };
            match digit(at) {
                Some((v, m)) if k < half || !m => {
                    d.push(v as u32);
                    if k < half {
                        set = set << 1 | m as u8;
                    }
                }
                _ => {
                    good = false;
                    break;
                }
            }
        }
        if !good {
            continue;
        }
        if half == 6 {
            let Some(first) = FIRST.iter().position(|f| *f == set) else { continue };
            d.insert(0, first as u32);
        } else if set != 0 {
            continue;
        }
        let sum: u32 = d.iter().rev().enumerate().map(|(i, v)| if i % 2 == 1 { v * 3 } else { *v }).sum();
        if sum.is_multiple_of(10) && d.iter().any(|v| *v != d[0]) {
            // American codes are the same with a zero in front.
            let skip = (half == 6 && d[0] == 0) as usize;
            return Some((n, d[skip..].iter().map(|v| char::from(b'0' + *v as u8)).collect()));
        }
    }
    None
}

/// Widths of bars and gaps for the symbols 0 to 105, six digits each.
const C128: &str = "212222222122222221121223121322131222122213122312132212221213221312231212112232122132122231113222\
123122123221223211221132221231213212223112312131311222321122321221312212322112322211212123212321\
232121111323131123131321112313132113132311211313231113231311112133112331132131113123113321133121\
313121211331231131213113213311213131311123311321331121312113312311332111314111221411431111111224\
111422121124121421141122141221112214112412122114122411142112142211241211221114413111241112134111\
111242121142121241114212124112124211411212421112421211212141214121412121111143111341131141114113\
114311411113411311113141114131311141411131211412211214211232";

fn code128(r: &[i32]) -> Option<(usize, String)> {
    let b = C128.as_bytes();
    let all = || b.as_chunks::<6>().0.iter().map(|c| std::array::from_fn::<u8, 6, _>(|i| c[i] - b'0'));
    let symbol = |at: usize| r.get(at..at + 6).and_then(|w| nearest(w, 11, all()));
    let start = symbol(0).filter(|s| (103..=105).contains(s))?;
    let unit = r[..6].iter().sum::<i32>() as f32 / 11.0;
    let mut v = vec![start];
    let mut at = 6;
    loop {
        // The end: 2 3 3 1 1 1 2, and nothing else has seven parts.
        if v.len() >= 3
            && let Some(w) = r.get(at..at + 7)
            && [2, 3, 3, 1, 1, 1, 2].iter().zip(w).all(|(p, w)| (*w as f32 / unit - *p as f32).abs() < 0.75)
        {
            break;
        }
        let s = symbol(at)?;
        let now = r[at..at + 6].iter().sum::<i32>() as f32 / 11.0;
        if (now / unit - 1.0).abs() > 0.25 || v.len() > 90 || s > 105 {
            return None;
        }
        v.push(s);
        at += 6;
    }
    let check = v.pop()?;
    let sum = v.iter().enumerate().map(|(i, s)| s * i.max(1)).sum::<usize>();
    if sum % 103 != check {
        return None;
    }
    let mut set = start;
    let mut shift = false;
    let mut out = String::new();
    for &s in &v[1..] {
        let now = if std::mem::take(&mut shift) { 103 + 104 - set } else { set };
        match (now, s) {
            (105, 0..=99) => out.push_str(&format!("{s:02}")),
            (_, 99) => set = 105,
            (105, 100) | (103, 100) => set = 104,
            (105, 101) | (104, 101) => set = 103,
            (103 | 104, 98) => shift = true,
            (_, 96..) => {}
            (104, _) => out.push(char::from(32 + s as u8)),
            (_, _) => out.push(char::from(if s < 64 { 32 + s as u8 } else { s as u8 - 64 })),
        }
    }
    (!out.trim().is_empty()).then_some((at + 7, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;
    use crate::geom::pt;

    fn draw(widths: &[u8], unit: i32, h: i32) -> Image {
        let w = widths.iter().map(|w| *w as i32).sum::<i32>() * unit;
        let mut img = Image::filled(w + 60, h + 40, 0xFFF4F4F4);
        let mut c = Canvas::on(&mut img, pt(0, 0));
        let mut x = 30;
        for (i, n) in widths.iter().enumerate() {
            let n = *n as i32 * unit;
            if i % 2 == 0 {
                c.fill_rect(rect(x, 20, n, h), 0xFF202020);
            }
            x += n;
        }
        img
    }

    fn ean13(s: &str) -> Vec<u8> {
        let d: Vec<usize> = s.bytes().map(|b| (b - b'0') as usize).collect();
        let mut v = vec![1, 1, 1];
        for i in 1..7 {
            let mut p = DIGITS[d[i]];
            if FIRST[d[0]] >> (6 - i) & 1 == 1 {
                p.reverse();
            }
            v.extend(p);
        }
        v.extend([1; 5]);
        for i in 7..13 {
            v.extend(DIGITS[d[i]]);
        }
        v.extend([1; 3]);
        v
    }

    fn c128(s: &str) -> Vec<u8> {
        let mut n = vec![104];
        n.extend(s.bytes().map(|b| b as usize - 32));
        let sum = n.iter().enumerate().map(|(i, s)| s * i.max(1)).sum::<usize>() % 103;
        n.push(sum);
        let mut v: Vec<u8> = n.iter().flat_map(|s| C128.as_bytes()[s * 6..s * 6 + 6].iter().map(|b| b - b'0')).collect();
        v.extend([2, 3, 3, 1, 1, 1, 2]);
        v
    }

    #[test]
    fn reads_goods_and_parcels() {
        assert_eq!(C128.len(), 106 * 6);
        for unit in [1, 2, 3] {
            let img = draw(&ean13("6901234567892"), unit, 60);
            let got = read_bars(&img);
            assert_eq!(got.len(), 1, "{unit}");
            assert_eq!(got[0].1, "6901234567892");
            assert!(got[0].0.h > 50 && got[0].0.x == 30);
            let img = draw(&c128("SF-1234567890 ok"), unit, 60);
            assert_eq!(read_bars(&img).first().map(|g| g.1.as_str()), Some("SF-1234567890 ok"), "{unit}");
            // Standing, and upside down.
            let up = read_bars(&img.rotate_cw());
            assert_eq!(up.first().map(|g| g.1.as_str()), Some("SF-1234567890 ok"), "{unit}");
            assert!(up[0].0.w > 50 && up[0].0.h > 100, "{:?}", up[0].0);
            assert_eq!(read_bars(&img.rotate_cw().rotate_cw()).len(), 1, "{unit}");
        }
        assert!(read_bars(&Image::filled(300, 200, 0xFFFFFFFF)).is_empty());
    }
}
