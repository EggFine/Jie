//! Pixels: one format everywhere. `0xAARRGGBB`, premultiplied, which is the
//! byte order every desktop wants on little-endian machines (BGRA in memory).

use crate::geom::{Rect, rect};

#[derive(Clone, Default)]
pub struct Image {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}x{})", self.w, self.h)
    }
}

impl Image {
    pub fn new(w: i32, h: i32) -> Image {
        Image { w, h, px: vec![0; (w.max(0) as usize) * (h.max(0) as usize)] }
    }

    pub fn filled(w: i32, h: i32, c: u32) -> Image {
        Image { w, h, px: vec![c; (w.max(0) as usize) * (h.max(0) as usize)] }
    }

    pub fn rect(&self) -> Rect {
        rect(0, 0, self.w, self.h)
    }

    pub fn row(&self, y: i32) -> &[u32] {
        let i = y as usize * self.w as usize;
        &self.px[i..i + self.w as usize]
    }

    pub fn row_mut(&mut self, y: i32) -> &mut [u32] {
        let i = y as usize * self.w as usize;
        let w = self.w as usize;
        &mut self.px[i..i + w]
    }

    pub fn get(&self, x: i32, y: i32) -> u32 {
        self.px[y as usize * self.w as usize + x as usize]
    }

    /// Like `get`, with coordinates pulled to the nearest edge pixel.
    pub fn get_clamped(&self, x: i32, y: i32) -> u32 {
        self.get(x.clamp(0, self.w - 1), y.clamp(0, self.h - 1))
    }

    pub fn crop(&self, r: Rect) -> Image {
        let r = r.intersect(&self.rect());
        let mut out = Vec::with_capacity(r.area() as usize);
        for y in r.y..r.bottom() {
            out.extend_from_slice(&self.row(y)[r.x as usize..r.right() as usize]);
        }
        Image { w: r.w, h: r.h, px: out }
    }

    /// Copy `src` so that its top-left corner lands on `(x, y)`.
    pub fn blit(&mut self, src: &Image, x: i32, y: i32) {
        let r = rect(x, y, src.w, src.h).intersect(&self.rect());
        for yy in r.y..r.bottom() {
            let s = &src.row(yy - y)[(r.x - x) as usize..(r.right() - x) as usize];
            self.row_mut(yy)[r.x as usize..r.right() as usize].copy_from_slice(s);
        }
    }

    pub fn rotate_cw(&self) -> Image {
        let mut out = Image::new(self.h, self.w);
        for y in 0..self.h {
            for (x, &p) in self.row(y).iter().enumerate() {
                out.px[x * self.h as usize + (self.h - 1 - y) as usize] = p;
            }
        }
        out
    }

    pub fn flip_h(&self) -> Image {
        let mut out = self.clone();
        for y in 0..self.h {
            out.row_mut(y).reverse();
        }
        out
    }

    /// Turned the way a camera's note says: 1 is as it is, 6 a quarter to the right.
    pub fn upright(self, note: u16) -> Image {
        match note {
            2 => self.flip_h(),
            3 => self.rotate_cw().rotate_cw(),
            4 => self.rotate_cw().rotate_cw().flip_h(),
            5 => self.rotate_cw().flip_h(),
            6 => self.rotate_cw(),
            7 => self.flip_h().rotate_cw(),
            8 => self.rotate_cw().rotate_cw().rotate_cw(),
            _ => self,
        }
    }

    /// Resize: averages covered pixels when shrinking, bilinear when growing.
    pub fn resized(&self, w: i32, h: i32) -> Image {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == (self.w, self.h) {
            return self.clone();
        }
        let mut out = Image::new(w, h);
        let xs = axis(self.w, w);
        let ys = axis(self.h, h);
        // Horizontal pass into 16-bit channels, then vertical.
        let mut tmp = vec![[0u16; 4]; w as usize * self.h as usize];
        for y in 0..self.h {
            let src = self.row(y);
            let dst = &mut tmp[(y * w) as usize..((y + 1) * w) as usize];
            for (d, (start, weights)) in dst.iter_mut().zip(&xs) {
                let mut acc = [0u32; 4];
                for (i, &k) in weights.iter().enumerate() {
                    let p = src[start + i];
                    for (c, a) in acc.iter_mut().enumerate() {
                        *a += ((p >> (c * 8)) & 255) * k;
                    }
                }
                *d = acc.map(|a| (a >> 8) as u16);
            }
        }
        for (y, (start, weights)) in ys.iter().enumerate() {
            let dst = out.row_mut(y as i32);
            for (x, d) in dst.iter_mut().enumerate() {
                let mut acc = [0u32; 4];
                for (i, &k) in weights.iter().enumerate() {
                    let p = &tmp[(start + i) * w as usize + x];
                    for c in 0..4 {
                        acc[c] += p[c] as u32 * k;
                    }
                }
                *d = (0..4).fold(0, |v, c| v | (((acc[c] + (1 << 23)) >> 24).min(255) << (c * 8)));
            }
        }
        out
    }

    /// Nearest-neighbour resize, for magnifying pixels on purpose.
    pub fn resized_nearest(&self, w: i32, h: i32) -> Image {
        let mut out = Image::new(w, h);
        for y in 0..h {
            let src = self.row((y as i64 * self.h as i64 / h as i64) as i32);
            for (x, d) in out.row_mut(y).iter_mut().enumerate() {
                *d = src[(x as i64 * self.w as i64 / w as i64) as usize];
            }
        }
        out
    }

    /// Set every pixel opaque; screen grabs often come with a garbage alpha byte.
    pub fn make_opaque(&mut self) {
        for p in &mut self.px {
            *p |= 0xFF00_0000;
        }
    }
}

/// For each output pixel: first source pixel and 16.16 weights summing to 65536.
fn axis(src: i32, dst: i32) -> Vec<(usize, Vec<u32>)> {
    let ratio = src as f64 / dst as f64;
    let reach = ratio.max(1.0);
    (0..dst)
        .map(|i| {
            let c = (i as f64 + 0.5) * ratio;
            let lo = ((c - reach).floor().max(0.0)) as i32;
            let hi = ((c + reach).ceil() as i32).min(src);
            let mut w: Vec<f64> = (lo..hi)
                .map(|s| {
                    if ratio > 1.0 {
                        // How much of this source pixel the output pixel covers.
                        let a = (s as f64).max(c - ratio / 2.0);
                        let b = (s as f64 + 1.0).min(c + ratio / 2.0);
                        (b - a).max(0.0)
                    } else {
                        (1.0 - (s as f64 + 0.5 - c).abs()).max(0.0)
                    }
                })
                .collect();
            let skip = w.iter().take_while(|&&v| v <= 0.0).count().min(w.len() - 1);
            w.drain(..skip);
            while w.len() > 1 && w[w.len() - 1] <= 0.0 {
                w.pop();
            }
            let sum: f64 = w.iter().sum::<f64>().max(1e-9);
            let mut k: Vec<u32> = w.iter().map(|v| (v / sum * 65536.0) as u32).collect();
            let rest = 65536 - k.iter().sum::<u32>();
            let mid = k.len() / 2;
            k[mid] += rest;
            (lo as usize + skip, k)
        })
        .collect()
}

pub const fn rgb(c: u32) -> u32 {
    c | 0xFF00_0000
}

/// Rec. 601 brightness, 0..=255.
pub const fn luma(p: u32) -> u32 {
    (((p >> 16) & 255) * 77 + ((p >> 8) & 255) * 150 + (p & 255) * 29) >> 8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_keeps_flat_colour_flat() {
        let a = Image::filled(37, 21, 0xFF4080C0);
        for (w, h) in [(10, 10), (37, 40), (74, 42), (1, 1), (36, 20)] {
            assert!(a.resized(w, h).px.iter().all(|&p| p == 0xFF4080C0), "{w}x{h}");
        }
    }

    #[test]
    fn four_turns_are_no_turn() {
        let mut a = Image::new(5, 3);
        for (i, p) in a.px.iter_mut().enumerate() {
            *p = i as u32;
        }
        let b = a.rotate_cw().rotate_cw().rotate_cw().rotate_cw();
        assert_eq!((b.w, b.h, b.px), (a.w, a.h, a.px.clone()));
        assert_eq!(a.rotate_cw().get(2, 0), a.get(0, 0));
    }

    #[test]
    fn halving_averages() {
        let a = Image { w: 2, h: 1, px: vec![0xFF000000, 0xFFFFFFFF] };
        let p = a.resized(1, 1).px[0];
        assert!((0x7E..=0x81).contains(&(p & 255)), "{p:x}");
    }
}
