//! Pixels as film has them: brightness for every pixel, colour for every four.

/// Brightness, and the two colours at half the size. Without gaps between rows.
#[derive(Clone)]
pub struct Planes {
    pub w: usize,
    pub h: usize,
    pub p: [Vec<u8>; 3],
}

impl Planes {
    /// Black.
    pub fn new(w: usize, h: usize) -> Planes {
        let (w, h) = (w.next_multiple_of(2), h.next_multiple_of(2));
        Planes { w, h, p: [vec![16; w * h], vec![128; w * h / 4], vec![128; w * h / 4]] }
    }

    /// From pixels, `w` by `h`, by the rules of HD television. The planes may be larger;
    /// the last row and column go on then.
    pub fn fill(&mut self, px: &[u32], w: usize, h: usize) {
        let (wide, rows) = (self.w, self.h);
        let [y, u, v] = &mut self.p;
        let n = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
        let per = (rows / 2).div_ceil(n).max(1);
        std::thread::scope(|s| {
            let parts = y.chunks_mut(wide * 2 * per).zip(u.chunks_mut(wide / 2 * per)).zip(v.chunks_mut(wide / 2 * per));
            for (i, ((y, u), v)) in parts.enumerate() {
                s.spawn(move || {
                    for r in 0..y.len() / wide / 2 {
                        let at = (i * per + r) * 2;
                        let row = |k: usize| &px[(at + k).min(h - 1) * w..][..w];
                        two_rows(
                            [row(0), row(1)],
                            &mut y[r * 2 * wide..][..2 * wide],
                            &mut u[r * wide / 2..][..wide / 2],
                            &mut v[r * wide / 2..][..wide / 2],
                        );
                    }
                });
            }
        });
    }
}

/// Back to pixels, `w` by `h`: brightness in rows of `wide`, and what asks for the two
/// colours of a place at half the size.
pub fn pixels(y: &[u8], wide: usize, uv: &(dyn Fn(usize, usize) -> (u8, u8) + Sync), w: usize, h: usize, out: &mut Vec<u32>) {
    out.resize(w * h, 0);
    let n = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    let per = h.div_ceil(2).div_ceil(n).max(1) * 2;
    std::thread::scope(|s| {
        for (i, part) in out.chunks_mut(w * per).enumerate() {
            s.spawn(move || {
                for (r, row) in part.chunks_mut(w).enumerate() {
                    let r = i * per + r;
                    let light = &y[r * wide..][..w];
                    let (mut cr, mut cg, mut cb) = (0, 0, 0);
                    for (x, p) in row.iter_mut().enumerate() {
                        if x % 2 == 0 {
                            let (u, v) = uv(x / 2, r / 2);
                            let (u, v) = (u as i32 - 128, v as i32 - 128);
                            (cr, cg, cb) = (459 * v + 128, -55 * u - 136 * v + 128, 541 * u + 128);
                        }
                        let l = 298 * (light[x] as i32 - 16);
                        let c = |v: i32| (v >> 8).clamp(0, 255) as u32;
                        *p = 0xFF00_0000 | c(l + cr) << 16 | c(l + cg) << 8 | c(l + cb);
                    }
                }
            });
        }
    });
}

fn two_rows(px: [&[u32]; 2], y: &mut [u8], u: &mut [u8], v: &mut [u8]) {
    let wide = u.len() * 2;
    let w = px[0].len();
    for (k, row) in px.iter().enumerate() {
        let to = &mut y[k * wide..][..wide];
        for (to, p) in to.iter_mut().zip(*row) {
            let (r, g, b) = (p >> 16 & 255, p >> 8 & 255, p & 255);
            *to = ((47 * r + 157 * g + 16 * b + 128 + (16 << 8)) >> 8) as u8;
        }
        if wide > w {
            let last = to[w - 1];
            to[w..].fill(last);
        }
    }
    for x in 0..u.len() {
        let (a, b) = ((x * 2).min(w - 1), (x * 2 + 1).min(w - 1));
        let four = [px[0][a], px[0][b], px[1][a], px[1][b]];
        let sum = |s: u32| four.iter().map(|p| (p >> s & 255) as i32).sum::<i32>();
        let (r, g, b) = (sum(16), sum(8), sum(0));
        u[x] = ((-26 * r - 86 * g + 112 * b + (128 << 10) + 512) >> 10).clamp(0, 255) as u8;
        v[x] = ((112 * r - 102 * g - 10 * b + (128 << 10) + 512) >> 10).clamp(0, 255) as u8;
    }
}

/// How far a page has been scrolled from one picture to the next: where the rows, or the
/// columns, of the old one are found again in the new one. Even numbers only.
pub fn shift(old: &Planes, new: &Planes) -> (i16, i16) {
    let (w, h) = (new.w, new.h);
    let rows = |p: &Planes| -> Vec<u32> {
        p.p[0].chunks_exact(w).map(|r| r[w / 4..w * 3 / 4].iter().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(*b as u32))).collect()
    };
    let (a, b) = (rows(old), rows(new));
    let changed = (0..h).filter(|y| a[*y] != b[*y]).count();
    if changed < 32 {
        return (0, 0);
    }
    // Rows that are like their neighbour say nothing.
    let telling: Vec<usize> = (1..h).filter(|y| b[*y] != b[*y - 1] && b[*y] != a[*y]).collect();
    let step = (telling.len() / 64).max(1);
    let few: Vec<usize> = telling.iter().copied().step_by(step).collect();
    let mut best = (0, 0i32);
    for d in (-(h as i32) / 2 / 2 * 2..=h as i32 / 2).step_by(2) {
        let hits = few.iter().filter(|y| usize::try_from(**y as i32 + d).ok().and_then(|y| a.get(y)) == Some(&b[**y])).count();
        if hits > best.0 {
            best = (hits, d);
        }
    }
    if best.0 * 3 > few.len() { (0, best.1 as i16) } else { (0, 0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greys_stay_grey() {
        for g in 0..=255u32 {
            let px = vec![0xFF00_0000 | g << 16 | g << 8 | g; 16];
            let mut p = Planes::new(4, 4);
            p.fill(&px, 4, 4);
            assert!(p.p[1].iter().chain(&p.p[2]).all(|c| *c == 128), "{g}");
            let mut back = Vec::new();
            pixels(&p.p[0], 4, &|_, _| (128, 128), 4, 4, &mut back);
            assert!((back[5] & 255).abs_diff(g) <= 1, "{g}: {:x}", back[5]);
        }
    }
}
