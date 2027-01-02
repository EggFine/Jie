//! Software renderer. Draws straight into a window's pixel buffer, only inside
//! the clip rectangle, so a mouse move costs a few thousand pixels instead of a
//! whole 4K frame.

use crate::geom::{Point, Rect, pt, rect};
use crate::image::Image;

/// `0xAARRGGBB`, straight alpha. Only the canvas turns it into premultiplied.
pub type Color = u32;

pub const fn with_alpha(c: Color, a: u32) -> Color {
    (c & 0x00FF_FFFF) | (a << 24)
}

/// Mix two opaque colours, `t` in 0..=255.
pub fn mix(a: Color, b: Color, t: u32) -> Color {
    let m = |s: u32| (((a >> s) & 255) * (255 - t) + ((b >> s) & 255) * t + 127) / 255;
    0xFF00_0000 | (m(16) << 16) | (m(8) << 8) | m(0)
}

#[inline(always)]
const fn div255(v: u32) -> u32 {
    (v + 128 + ((v + 128) >> 8)) >> 8
}

/// Multiply all four channels by `a / 255`.
#[inline(always)]
pub const fn scale_px(p: u32, a: u32) -> u32 {
    let rb = (p & 0x00FF_00FF) * a + 0x0080_0080;
    let ag = ((p >> 8) & 0x00FF_00FF) * a + 0x0080_0080;
    let rb = ((rb + ((rb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
    let ag = (ag + ((ag >> 8) & 0x00FF_00FF)) & 0xFF00_FF00;
    rb | ag
}

/// Premultiplied source over premultiplied destination.
#[inline(always)]
pub const fn over(dst: u32, src: u32) -> u32 {
    src + scale_px(dst, 255 - (src >> 24))
}

pub const fn premul(c: Color) -> u32 {
    let a = c >> 24;
    (a << 24) | (scale_px(c | 0xFF00_0000, a) & 0x00FF_FFFF)
}

/// Coverage bitmap: glyphs, icons, brush strokes.
#[derive(Clone, Debug, Default)]
pub struct Mask {
    pub r: Rect,
    pub a: Vec<u8>,
}

impl Mask {
    pub fn new(r: Rect) -> Mask {
        Mask { r, a: vec![0; r.area() as usize] }
    }

    pub fn row(&self, y: i32) -> &[u8] {
        let i = (y - self.r.y) as usize * self.r.w as usize;
        &self.a[i..i + self.r.w as usize]
    }

    /// Enlarge to hold `r`, keeping what is already there.
    pub fn grow_to(&mut self, r: Rect) {
        if self.r.contains_rect(&r) && !self.r.is_empty() {
            return;
        }
        // Grow generously so that a long brush stroke doesn't copy every move.
        let n = self.r.union(&r.grow(64));
        let mut out = Mask::new(n);
        for y in self.r.y..self.r.bottom() {
            let i = (y - n.y) as usize * n.w as usize + (self.r.x - n.x) as usize;
            out.a[i..i + self.r.w as usize].copy_from_slice(self.row(y));
        }
        *self = out;
    }

    /// Stamp one round-ended line segment; overlaps take the stronger coverage,
    /// so joints never get darker or bolder than the rest.
    pub fn capsule(&mut self, ax: f32, ay: f32, bx: f32, by: f32, radius: f32) {
        let m = radius + 1.0;
        let b = rect_around(ax.min(bx) - m, ay.min(by) - m, ax.max(bx) + m, ay.max(by) + m);
        self.grow_to(b);
        let (dx, dy) = (bx - ax, by - ay);
        let inv = 1.0 / (dx * dx + dy * dy).max(1e-6);
        for y in b.y..b.bottom() {
            let py = y as f32 + 0.5 - ay;
            let base = (y - self.r.y) as usize * self.r.w as usize;
            for x in b.x..b.right() {
                let px = x as f32 + 0.5 - ax;
                let t = ((px * dx + py * dy) * inv).clamp(0.0, 1.0);
                let (ex, ey) = (px - dx * t, py - dy * t);
                let d2 = ex * ex + ey * ey;
                if d2 < m * m {
                    let c = (radius + 0.5 - d2.sqrt()).clamp(0.0, 1.0);
                    let v = (c * 255.0 + 0.5) as u8;
                    let cell = &mut self.a[base + (x - self.r.x) as usize];
                    *cell = (*cell).max(v);
                }
            }
        }
    }
}

pub fn rect_around(l: f32, t: f32, r: f32, b: f32) -> Rect {
    Rect::from_edges(l.floor() as i32, t.floor() as i32, r.ceil() as i32, b.ceil() as i32)
}

/// Vector outline, flattened to straight edges as it is built.
#[derive(Clone, Default)]
pub struct Path {
    edges: Vec<[f32; 4]>,
    start: (f32, f32),
    cur: (f32, f32),
}

impl Path {
    pub fn new() -> Path {
        Path::default()
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.start = (x, y);
        self.cur = (x, y);
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        self.edges.push([self.cur.0, self.cur.1, x, y]);
        self.cur = (x, y);
    }

    pub fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x0, y0) = self.cur;
        let bend = (x0 - 2.0 * x1 + x).abs() + (y0 - 2.0 * y1 + y).abs();
        let n = ((bend * 4.0).sqrt().ceil() as i32).clamp(1, 64);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            self.line_to(u * u * x0 + 2.0 * u * t * x1 + t * t * x, u * u * y0 + 2.0 * u * t * y1 + t * t * y);
        }
    }

    pub fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x0, y0) = self.cur;
        let bend = (x0 - 2.0 * x1 + x2).abs().max((x1 - 2.0 * x2 + x).abs()) + (y0 - 2.0 * y1 + y2).abs().max((y1 - 2.0 * y2 + y).abs());
        let n = ((bend * 14.0).sqrt().ceil() as i32).clamp(1, 160);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.line_to(a * x0 + b * x1 + c * x2 + d * x, a * y0 + b * y1 + c * y2 + d * y);
        }
    }

    pub fn close(&mut self) {
        if self.cur != self.start {
            let (x, y) = self.start;
            self.line_to(x, y);
        }
    }

    /// Ellipse; `hole` reverses the direction so that it cuts out of another shape.
    pub fn ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, hole: bool) {
        const K: f32 = 0.552_284_8;
        let s = if hole { -1.0 } else { 1.0 };
        let (kx, ky) = (rx * K, ry * K * s);
        let ry = ry * s;
        self.move_to(cx + rx, cy);
        self.cubic_to(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry);
        self.cubic_to(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy);
        self.cubic_to(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry);
        self.cubic_to(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy);
        self.close();
    }

    pub fn rrect(&mut self, l: f32, t: f32, r: f32, b: f32, rad: f32, hole: bool) {
        let rad = rad.min((r - l) / 2.0).min((b - t) / 2.0).max(0.0);
        let k = rad * (1.0 - 0.552_284_8);
        if !hole {
            self.move_to(l + rad, t);
            self.line_to(r - rad, t);
            self.cubic_to(r - k, t, r, t + k, r, t + rad);
            self.line_to(r, b - rad);
            self.cubic_to(r, b - k, r - k, b, r - rad, b);
            self.line_to(l + rad, b);
            self.cubic_to(l + k, b, l, b - k, l, b - rad);
            self.line_to(l, t + rad);
            self.cubic_to(l, t + k, l + k, t, l + rad, t);
        } else {
            self.move_to(l + rad, t);
            self.cubic_to(l + k, t, l, t + k, l, t + rad);
            self.line_to(l, b - rad);
            self.cubic_to(l, b - k, l + k, b, l + rad, b);
            self.line_to(r - rad, b);
            self.cubic_to(r - k, b, r, b - k, r, b - rad);
            self.line_to(r, t + rad);
            self.cubic_to(r, t + k, r - k, t, r - rad, t);
        }
        self.close();
    }

    pub fn polygon(&mut self, pts: &[(f32, f32)]) {
        for (i, &(x, y)) in pts.iter().enumerate() {
            if i == 0 { self.move_to(x, y) } else { self.line_to(x, y) }
        }
        self.close();
    }

    pub fn bounds(&self) -> Rect {
        if self.edges.is_empty() {
            return Rect::EMPTY;
        }
        let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for e in &self.edges {
            l = l.min(e[0]).min(e[2]);
            r = r.max(e[0]).max(e[2]);
            t = t.min(e[1]).min(e[3]);
            b = b.max(e[1]).max(e[3]);
        }
        rect_around(l, t, r, b)
    }

    /// Exact-area scan conversion. Calls `span(y, x0, x1, coverage)` for every
    /// run of equally covered pixels, left to right, inside `clip`.
    pub fn fill(&self, clip: Rect, span: &mut dyn FnMut(i32, i32, i32, u8)) {
        let area = self.bounds().intersect(&clip);
        if area.is_empty() {
            return;
        }
        let mut edges: Vec<[f32; 4]> = self.edges.iter().copied().filter(|e| e[1] != e[3] && e[1].min(e[3]) < area.bottom() as f32).collect();
        edges.sort_by(|a, b| a[1].min(a[3]).total_cmp(&b[1].min(b[3])));
        let mut next = 0;
        let mut active: Vec<[f32; 4]> = Vec::new();
        let mut cells: Vec<(i32, f32)> = Vec::new();
        for y in area.y..area.bottom() {
            let (top, bot) = (y as f32, y as f32 + 1.0);
            while next < edges.len() && edges[next][1].min(edges[next][3]) < bot {
                active.push(edges[next]);
                next += 1;
            }
            active.retain(|e| e[1].max(e[3]) > top);
            cells.clear();
            for e in &active {
                let ya = e[1].clamp(top, bot);
                let yb = e[3].clamp(top, bot);
                if ya == yb {
                    continue;
                }
                let k = (e[2] - e[0]) / (e[3] - e[1]);
                let xa = e[0] + (ya - e[1]) * k;
                let xb = e[0] + (yb - e[1]) * k;
                deposit(&mut cells, xa, xb, yb - ya, area.x, area.right());
            }
            cells.sort_unstable_by_key(|c| c.0);
            let mut acc = 0.0f32;
            let mut i = 0;
            while i < cells.len() {
                let x = cells[i].0;
                while i < cells.len() && cells[i].0 == x {
                    acc += cells[i].1;
                    i += 1;
                }
                let end = if i < cells.len() { cells[i].0 } else { area.right() };
                let cov = (acc.abs().min(1.0) * 255.0 + 0.5) as u8;
                let (x0, x1) = (x.max(area.x), end.min(area.right()));
                if cov > 0 && x1 > x0 {
                    span(y, x0, x1, cov);
                }
            }
        }
    }

    pub fn to_mask(&self) -> Mask {
        let r = self.bounds();
        let mut m = Mask::new(r);
        self.fill(r, &mut |y, x0, x1, c| {
            let i = (y - r.y) as usize * r.w as usize;
            m.a[i + (x0 - r.x) as usize..i + (x1 - r.x) as usize].fill(c);
        });
        m
    }
}

/// Record how one edge piece inside a pixel row changes coverage: cell `x`
/// holds the change that applies from pixel `x` rightwards.
fn deposit(cells: &mut Vec<(i32, f32)>, xa: f32, xb: f32, d: f32, left: i32, right: i32) {
    let (x0, x1) = if xa < xb { (xa, xb) } else { (xb, xa) };
    if x0 >= right as f32 {
        return;
    }
    if x1 <= left as f32 {
        cells.push((left, d));
        return;
    }
    let c0 = x0.floor();
    let i0 = c0 as i32;
    let c1 = x1.ceil();
    let i1 = c1 as i32;
    if i1 <= i0 + 1 {
        let m = 0.5 * (x0 + x1) - c0;
        cells.push((i0, d - d * m));
        cells.push((i0 + 1, d * m));
        return;
    }
    // The piece crosses several pixels: walk the running total of its area.
    let inv = 1.0 / (x1 - x0);
    let mut prev = 0.0;
    for i in i0..=i1 {
        // Share of the height that lies left of pixel i's right edge, averaged.
        let total = if i == i1 {
            1.0
        } else {
            let a = (i as f32).max(x0);
            let b = (i as f32 + 1.0).min(x1);
            let before = (a - x0) * inv;
            let inside = (b - a) * inv;
            before + inside * ((i as f32 + 1.0) - 0.5 * (a + b))
        };
        cells.push((i, d * (total - prev)));
        prev = total;
    }
}

/// Where drawing goes: a pixel buffer that shows the area `bounds` of the desktop.
pub struct Canvas<'a> {
    px: &'a mut [u32],
    stride: usize,
    pub bounds: Rect,
    pub clip: Rect,
}

impl<'a> Canvas<'a> {
    pub fn new(px: &'a mut [u32], stride: usize, bounds: Rect) -> Canvas<'a> {
        assert!(px.len() >= stride * bounds.h.max(0) as usize && stride >= bounds.w.max(0) as usize);
        Canvas { px, stride, bounds, clip: bounds }
    }

    pub fn on(img: &'a mut Image, origin: Point) -> Canvas<'a> {
        let b = rect(origin.x, origin.y, img.w, img.h);
        let s = img.w as usize;
        Canvas::new(&mut img.px, s, b)
    }

    pub fn with_clip<R>(&mut self, r: Rect, f: impl FnOnce(&mut Canvas) -> R) -> Option<R> {
        let old = self.clip;
        self.clip = old.intersect(&r);
        let out = (!self.clip.is_empty()).then(|| f(self));
        self.clip = old;
        out
    }

    pub fn sees(&self, r: Rect) -> bool {
        self.clip.intersects(&r)
    }

    /// Pixels `x0..x1` of row `y`; the caller has clipped already.
    #[inline(always)]
    fn span(&mut self, y: i32, x0: i32, x1: i32) -> &mut [u32] {
        let i = (y - self.bounds.y) as usize * self.stride;
        &mut self.px[i + (x0 - self.bounds.x) as usize..i + (x1 - self.bounds.x) as usize]
    }

    pub fn get(&self, p: Point) -> u32 {
        if !self.bounds.contains(p) {
            return 0;
        }
        self.px[(p.y - self.bounds.y) as usize * self.stride + (p.x - self.bounds.x) as usize]
    }

    /// Replace pixels, alpha included.
    pub fn clear(&mut self, r: Rect, c: Color) {
        let r = r.intersect(&self.clip);
        let p = premul(c);
        for y in r.y..r.bottom() {
            self.span(y, r.x, r.right()).fill(p);
        }
    }

    pub fn fill_rect(&mut self, r: Rect, c: Color) {
        if c >> 24 == 255 {
            return self.clear(r, c);
        }
        let r = r.intersect(&self.clip);
        let s = premul(c);
        for y in r.y..r.bottom() {
            for d in self.span(y, r.x, r.right()) {
                *d = over(*d, s);
            }
        }
    }

    /// One-sided frame: `w` pixels wide, lying inside `r`.
    pub fn frame(&mut self, r: Rect, w: i32, c: Color) {
        let mut v = Vec::with_capacity(4);
        r.subtract(&r.grow(-w), &mut v);
        for p in v {
            self.fill_rect(p, c);
        }
    }

    /// Darken towards black, keeping `keep / 256` of the brightness.
    pub fn dim(&mut self, r: Rect, keep: u32) {
        let r = r.intersect(&self.clip);
        for y in r.y..r.bottom() {
            for d in self.span(y, r.x, r.right()) {
                let rb = (((*d & 0x00FF_00FF) * keep) >> 8) & 0x00FF_00FF;
                let g = (((*d & 0x0000_FF00) * keep) >> 8) & 0x0000_FF00;
                *d = (*d & 0xFF00_0000) | rb | g;
            }
        }
    }

    /// Copy opaque pixels 1:1.
    pub fn blit(&mut self, img: &Image, at: Point) {
        let r = rect(at.x, at.y, img.w, img.h).intersect(&self.clip);
        for y in r.y..r.bottom() {
            let s = &img.row(y - at.y)[(r.x - at.x) as usize..(r.right() - at.x) as usize];
            self.span(y, r.x, r.right()).copy_from_slice(s);
        }
    }

    /// Blend a premultiplied image, with overall opacity `a` (0..=255).
    pub fn blend(&mut self, img: &Image, at: Point, a: u32) {
        let r = rect(at.x, at.y, img.w, img.h).intersect(&self.clip);
        for y in r.y..r.bottom() {
            let s = &img.row(y - at.y)[(r.x - at.x) as usize..(r.right() - at.x) as usize];
            for (d, &s) in self.span(y, r.x, r.right()).iter_mut().zip(s) {
                *d = over(*d, if a == 255 { s } else { scale_px(s, a) });
            }
        }
    }

    /// Blend one row of a premultiplied picture, already cut to the clip.
    pub fn blend_row(&mut self, row: &[u32], at: Point, a: u8) {
        for (d, &s) in self.span(at.y, at.x, at.x + row.len() as i32).iter_mut().zip(row) {
            *d = over(*d, if a == 255 { s } else { scale_px(s, a as u32) });
        }
    }

    pub fn mask(&mut self, m: &Mask, dx: i32, dy: i32, c: Color) {
        let r = m.r.offset(dx, dy).intersect(&self.clip);
        let s = premul(c);
        for y in r.y..r.bottom() {
            let row = &m.row(y - dy)[(r.x - dx - m.r.x) as usize..(r.right() - dx - m.r.x) as usize];
            for (d, &a) in self.span(y, r.x, r.right()).iter_mut().zip(row) {
                if a == 255 {
                    *d = over(*d, s);
                } else if a > 0 {
                    *d = over(*d, scale_px(s, a as u32));
                }
            }
        }
    }

    /// Highlighter: multiplies, so that text under it stays black.
    pub fn mask_multiply(&mut self, m: &Mask, c: Color) {
        self.mask_with(m, |d, s| div255(d * ((c >> s) & 255)));
    }

    /// Highlighter for dark pictures: adds light, so that text stays white.
    pub fn mask_screen(&mut self, m: &Mask, c: Color) {
        self.mask_with(m, |d, s| d + div255((255 - d) * ((c >> s) & 255)));
    }

    fn mask_with(&mut self, m: &Mask, f: impl Fn(u32, u32) -> u32) {
        let r = m.r.intersect(&self.clip);
        for y in r.y..r.bottom() {
            let row = &m.row(y)[(r.x - m.r.x) as usize..(r.right() - m.r.x) as usize];
            for (d, &a) in self.span(y, r.x, r.right()).iter_mut().zip(row) {
                if a > 0 {
                    let mut out = *d & 0xFF00_0000;
                    for s in [16, 8, 0] {
                        let dc = (*d >> s) & 255;
                        out |= div255(dc * (255 - a as u32) + f(dc, s) * a as u32) << s;
                    }
                    *d = out;
                }
            }
        }
    }

    pub fn fill(&mut self, path: &Path, c: Color) {
        let s = premul(c);
        let clip = self.clip;
        path.fill(clip, &mut |y, x0, x1, cov| {
            let s = if cov == 255 { s } else { scale_px(s, cov as u32) };
            if s >> 24 == 255 {
                self.span(y, x0, x1).fill(s);
            } else {
                for d in self.span(y, x0, x1) {
                    *d = over(*d, s);
                }
            }
        });
    }

    pub fn fill_rrect(&mut self, r: Rect, rad: f32, c: Color) {
        if !self.sees(r) {
            return;
        }
        let mut p = Path::new();
        p.rrect(r.x as f32, r.y as f32, r.right() as f32, r.bottom() as f32, rad, false);
        self.fill(&p, c);
    }

    /// Outline of width `w` lying inside `r`.
    pub fn stroke_rrect(&mut self, r: Rect, rad: f32, w: f32, c: Color) {
        let mut p = Path::new();
        let (l, t, rr, b) = (r.x as f32, r.y as f32, r.right() as f32, r.bottom() as f32);
        p.rrect(l, t, rr, b, rad, false);
        p.rrect(l + w, t + w, rr - w, b - w, (rad - w).max(0.0), true);
        self.fill(&p, c);
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Color) {
        let mut p = Path::new();
        p.ellipse(cx, cy, r, r, false);
        self.fill(&p, c);
    }

    pub fn line(&mut self, ax: f32, ay: f32, bx: f32, by: f32, w: f32, c: Color) {
        let m = w / 2.0 + 1.0;
        if !self.sees(rect_around(ax.min(bx) - m, ay.min(by) - m, ax.max(bx) + m, ay.max(by) + m)) {
            return;
        }
        let mut p = Path::new();
        capsule_path(&mut p, ax, ay, bx, by, w / 2.0);
        self.fill(&p, c);
    }

    /// Soft drop shadow of a rounded box. Drawn only outside the box itself.
    pub fn shadow(&mut self, r: Rect, rad: f32, blur: f32, dy: i32, strength: u32) {
        let s = r.offset(0, dy);
        let area = s.grow(blur.ceil() as i32).intersect(&self.clip);
        let (cx, cy) = (s.x as f32 + s.w as f32 / 2.0, s.y as f32 + s.h as f32 / 2.0);
        let (hx, hy) = (s.w as f32 / 2.0 - rad, s.h as f32 / 2.0 - rad);
        let inner = r.grow(-(rad as i32) / 2 - 1);
        for y in area.y..area.bottom() {
            let qy = (y as f32 + 0.5 - cy).abs() - hy;
            let skip = y >= inner.y && y < inner.bottom();
            for x in area.x..area.right() {
                if skip && x >= inner.x && x < inner.right() {
                    continue;
                }
                let qx = (x as f32 + 0.5 - cx).abs() - hx;
                let (ox, oy) = (qx.max(0.0), qy.max(0.0));
                let d = (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - rad;
                let t = (0.5 - d / (2.0 * blur)).clamp(0.0, 1.0);
                let a = (t * t * (3.0 - 2.0 * t) * strength as f32) as u32;
                if a > 0 {
                    let p = &mut self.span(y, x, x + 1)[0];
                    *p = over(*p, a << 24);
                }
            }
        }
    }
}

/// Round-ended line as an outline.
pub fn capsule_path(p: &mut Path, ax: f32, ay: f32, bx: f32, by: f32, r: f32) {
    let (dx, dy) = (bx - ax, by - ay);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.01 {
        return p.ellipse(ax, ay, r, r, false);
    }
    let (ux, uy) = (dx / len * r, dy / len * r);
    const K: f32 = 0.552_284_8;
    let (nx, ny) = (-uy, ux);
    p.move_to(ax + nx, ay + ny);
    p.cubic_to(ax + nx - ux * K, ay + ny - uy * K, ax - ux + nx * K, ay - uy + ny * K, ax - ux, ay - uy);
    p.cubic_to(ax - ux - nx * K, ay - uy - ny * K, ax - nx - ux * K, ay - ny - uy * K, ax - nx, ay - ny);
    p.line_to(bx - nx, by - ny);
    p.cubic_to(bx - nx + ux * K, by - ny + uy * K, bx + ux - nx * K, by + uy - ny * K, bx + ux, by + uy);
    p.cubic_to(bx + ux + nx * K, by + uy + ny * K, bx + nx + ux * K, by + ny + uy * K, bx + nx, by + ny);
    p.close();
}

/// Smooth a hand-drawn line: a light low-pass against jitter, then curves
/// through the midpoints. Returns points close enough to join with segments.
pub fn smooth(raw: &[(f32, f32)]) -> Vec<(f32, f32)> {
    if raw.len() < 3 {
        return raw.to_vec();
    }
    let n = raw.len();
    let f: Vec<(f32, f32)> = (0..n)
        .map(|i| {
            if i == 0 || i == n - 1 {
                return raw[i];
            }
            let (a, b, c) = (raw[i - 1], raw[i], raw[i + 1]);
            ((a.0 + 2.0 * b.0 + c.0) / 4.0, (a.1 + 2.0 * b.1 + c.1) / 4.0)
        })
        .collect();
    let mut out = vec![f[0]];
    for i in 1..n - 1 {
        let p0 = *out.last().unwrap();
        let c = f[i];
        let end = if i == n - 2 { f[n - 1] } else { ((c.0 + f[i + 1].0) / 2.0, (c.1 + f[i + 1].1) / 2.0) };
        let bend = (p0.0 - 2.0 * c.0 + end.0).abs() + (p0.1 - 2.0 * c.1 + end.1).abs();
        let steps = ((bend * 1.5).sqrt().ceil() as i32).clamp(1, 24);
        for s in 1..=steps {
            let t = s as f32 / steps as f32;
            let u = 1.0 - t;
            out.push((u * u * p0.0 + 2.0 * u * t * c.0 + t * t * end.0, u * u * p0.1 + 2.0 * u * t * c.1 + t * t * end.1));
        }
    }
    out
}

pub fn round_pt(x: f32, y: f32) -> Point {
    pt(x.round() as i32, y.round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total(m: &Mask) -> f32 {
        m.a.iter().map(|&a| a as f32 / 255.0).sum()
    }

    #[test]
    fn filled_shapes_have_the_right_area() {
        let mut p = Path::new();
        p.ellipse(50.3, 40.7, 30.0, 20.0, false);
        assert!((total(&p.to_mask()) - std::f32::consts::PI * 600.0).abs() < 4.0);
        p.ellipse(50.3, 40.7, 25.0, 15.0, true);
        assert!((total(&p.to_mask()) - std::f32::consts::PI * 225.0).abs() < 4.0);
        let mut q = Path::new();
        q.polygon(&[(1.25, 1.5), (91.0, 7.0), (40.0, 63.5)]);
        let want = 0.5 * ((91.0 - 1.25) * (63.5 - 1.5) - (40.0 - 1.25) * (7.0 - 1.5f32)).abs();
        assert!((total(&q.to_mask()) - want).abs() < 3.0);
    }

    #[test]
    fn clipping_never_changes_a_pixel() {
        let mut p = Path::new();
        p.polygon(&[(-20.0, 3.0), (77.7, -9.0), (60.0, 90.0), (10.0, 40.0)]);
        p.ellipse(30.0, 30.0, 12.0, 9.0, true);
        let whole = p.to_mask();
        for clip in [rect(0, 0, 50, 50), rect(20, 20, 7, 3), rect(-30, 10, 200, 1), rect(59, 0, 40, 90)] {
            let mut part = Mask::new(clip);
            p.fill(clip, &mut |y, x0, x1, c| {
                for x in x0..x1 {
                    part.a[((y - clip.y) * clip.w + x - clip.x) as usize] = c;
                }
            });
            let both = whole.r.intersect(&clip);
            for y in both.y..both.bottom() {
                for x in both.x..both.right() {
                    let a = whole.row(y)[(x - whole.r.x) as usize] as i32;
                    let b = part.row(y)[(x - clip.x) as usize] as i32;
                    assert!((a - b).abs() <= 1, "{clip:?} {x},{y}: {a} vs {b}");
                }
            }
        }
    }

    #[test]
    fn opaque_over_wins_and_transparent_leaves() {
        assert_eq!(over(0xFF123456, premul(0xFFABCDEF)), 0xFFABCDEF);
        assert_eq!(over(0xFF123456, premul(0x00ABCDEF)), 0xFF123456);
        for a in 0..=255 {
            assert_eq!(over(0xFFFFFFFF, premul(with_alpha(0xFFFFFF, a))), 0xFFFFFFFF, "alpha {a}");
        }
    }

    #[test]
    fn brush_overlap_is_not_darker() {
        let mut m = Mask::default();
        for _ in 0..5 {
            m.capsule(10.0, 10.0, 40.0, 10.0, 3.0);
        }
        let mut once = Mask::default();
        once.capsule(10.0, 10.0, 40.0, 10.0, 3.0);
        assert_eq!(m.a, once.a);
    }
}
