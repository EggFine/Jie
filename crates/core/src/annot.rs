//! Everything that can be drawn on a screenshot. Annotations stay objects until
//! the picture is exported, so any of them can be moved, resized, recoloured or
//! deleted at any time.

use crate::canvas::{Canvas, Color, Mask, Path, capsule_path, mix, rect_around, with_alpha};
use crate::geom::{Point, Rect, pt, rect};
use crate::image::{Image, luma};
use crate::text::{Fonts, Line, dilate};
use crate::ui::contrast;
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

pub type P = (f32, f32);

pub fn fp(p: Point) -> P {
    // Aim at the middle of the pixel under the pointer.
    (p.x as f32 + 0.5, p.y as f32 + 0.5)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Hide {
    #[default]
    Pixels,
    Blur,
    Solid,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TextLook {
    #[default]
    Plain,
    Outlined,
    Filled,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Rect {
        a: P,
        b: P,
        filled: bool,
    },
    Ellipse {
        a: P,
        b: P,
        filled: bool,
    },
    /// `bend` is how far the middle stands aside, as a share of the length.
    Arrow {
        a: P,
        b: P,
        bend: f32,
        head: bool,
    },
    Pen {
        stroke: Rc<Stroke>,
    },
    Marker {
        stroke: Rc<Stroke>,
    },
    Text {
        at: P,
        text: String,
        look: TextLook,
    },
    Number {
        at: P,
        n: u32,
        tip: Option<P>,
    },
    Hide {
        a: P,
        b: P,
        how: Hide,
    },
    HideBrush {
        stroke: Rc<Stroke>,
        how: Hide,
    },
    Spotlight {
        a: P,
        b: P,
    },
    /// What lies between `a` and `b`, shown larger around `at`.
    Glass {
        a: P,
        b: P,
        at: P,
    },
}

#[derive(Clone, Debug)]
pub struct Annot {
    pub kind: Kind,
    pub color: Color,
    /// Line width, font size or cell size, in physical pixels.
    pub size: f32,
    /// Changes whenever the annotation does, so the screen knows to redraw.
    pub rev: u64,
    cells: OnceCell<Rc<Cells>>,
    larger: RefCell<Option<(u64, Rc<Image>)>>,
}

/// A freehand line: smoothed while it is drawn, never revised afterwards.
#[derive(Clone, Debug, Default)]
pub struct Stroke {
    pub mask: Mask,
    /// Smoothed curve, for hit tests and moving.
    pub pts: Vec<P>,
    soft: P,
    mid: P,
    started: bool,
}

impl Stroke {
    /// Add a pointer position; returns the area that changed.
    pub fn add(&mut self, p: P, radius: f32) -> Rect {
        if !self.started {
            self.started = true;
            (self.soft, self.mid) = (p, p);
            self.pts.push(p);
            self.mask.capsule(p.0, p.1, p.0, p.1, radius);
            return rect_around(p.0 - radius - 2.0, p.1 - radius - 2.0, p.0 + radius + 2.0, p.1 + radius + 2.0);
        }
        // Low-pass against hand jitter, then a curve through the midpoints.
        let old = self.soft;
        self.soft = (old.0 + (p.0 - old.0) * 0.55, old.1 + (p.1 - old.1) * 0.55);
        let end = ((old.0 + self.soft.0) / 2.0, (old.1 + self.soft.1) / 2.0);
        self.curve(old, end, radius)
    }

    fn curve(&mut self, c: P, end: P, radius: f32) -> Rect {
        let a = self.mid;
        let bend = (a.0 - 2.0 * c.0 + end.0).abs() + (a.1 - 2.0 * c.1 + end.1).abs();
        let n = ((bend * 2.0).sqrt().ceil() as i32).clamp(1, 32);
        let mut from = a;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let q = (u * u * a.0 + 2.0 * u * t * c.0 + t * t * end.0, u * u * a.1 + 2.0 * u * t * c.1 + t * t * end.1);
            self.mask.capsule(from.0, from.1, q.0, q.1, radius);
            self.pts.push(q);
            from = q;
        }
        self.mid = end;
        let m = radius + 2.0;
        rect_around(a.0.min(c.0).min(end.0) - m, a.1.min(c.1).min(end.1) - m, a.0.max(c.0).max(end.0) + m, a.1.max(c.1).max(end.1) + m)
    }

    /// Run the line out to where the pointer really stopped.
    pub fn finish(&mut self, p: P, radius: f32) {
        if self.started {
            let c = self.soft;
            self.curve(c, p, radius);
        }
    }

    pub fn straight(a: P, b: P, radius: f32) -> Stroke {
        let mut s = Stroke { pts: vec![a, b], started: true, ..Stroke::default() };
        s.mask.capsule(a.0, a.1, b.0, b.1, radius);
        s
    }

    pub fn through(pts: Vec<P>, radius: f32) -> Stroke {
        let mut s = Stroke { started: true, ..Stroke::default() };
        if pts.len() == 1 {
            s.mask.capsule(pts[0].0, pts[0].1, pts[0].0, pts[0].1, radius);
        }
        for w in pts.windows(2) {
            s.mask.capsule(w[0].0, w[0].1, w[1].0, w[1].1, radius);
        }
        s.pts = pts;
        s
    }
}

fn next_rev() -> u64 {
    thread_local!(static N: std::cell::Cell<u64> = const { std::cell::Cell::new(1) });
    N.with(|n| {
        n.set(n.get() + 1);
        n.get()
    })
}

/// Averages for hiding content. Each cell is quantised and nudged by noise, so
/// the original cannot be searched for by re-pixelating guesses.
#[derive(Debug)]
pub struct Cells {
    r: Rect,
    size: i32,
    cols: i32,
    rows: i32,
    c: Vec<u32>,
}

impl Cells {
    fn of(area: Rect, size: i32, base: &dyn Fn(Point) -> u32) -> Cells {
        // Cells sit on a fixed grid, so the pattern doesn't crawl while resizing.
        let (x0, y0) = (area.x.div_euclid(size) * size, area.y.div_euclid(size) * size);
        let cols = (area.right() - x0 + size - 1) / size;
        let rows = (area.bottom() - y0 + size - 1) / size;
        let step = (size / 6).max(1) as usize;
        let mut c = Vec::with_capacity((cols * rows) as usize);
        for j in 0..rows {
            for i in 0..cols {
                let (cx, cy) = (x0 + i * size, y0 + j * size);
                let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
                // Reach into the neighbours: a cell is never a plain average of itself.
                let reach = size / 3;
                for y in (cy - reach..cy + size + reach).step_by(step) {
                    for x in (cx - reach..cx + size + reach).step_by(step) {
                        let p = base(pt(x, y));
                        r += (p >> 16) & 255;
                        g += (p >> 8) & 255;
                        b += p & 255;
                        n += 1;
                    }
                }
                let mut h = (i as u32).wrapping_mul(0x9E3779B1) ^ (j as u32).wrapping_mul(0x85EBCA77) ^ size as u32;
                h = (h ^ (h >> 15)).wrapping_mul(0x2C1B3C6D);
                let noise = ((h >> 24) % 13) as i32 - 6;
                let q = |v: u32| (((v / n) as i32 / 12 * 12 + 6 + noise).clamp(0, 255)) as u32;
                c.push(0xFF000000 | q(r) << 16 | q(g) << 8 | q(b));
            }
        }
        Cells { r: rect(x0, y0, cols * size, rows * size), size, cols, rows, c }
    }

    fn cell(&self, i: i32, j: i32) -> u32 {
        self.c[(j.clamp(0, self.rows - 1) * self.cols + i.clamp(0, self.cols - 1)) as usize]
    }

    fn pixel(&self, x: i32, y: i32) -> u32 {
        self.cell((x - self.r.x) / self.size, (y - self.r.y) / self.size)
    }

    fn smooth(&self, x: i32, y: i32) -> u32 {
        let s = self.size;
        let (fx, fy) = (x - self.r.x - s / 2, y - self.r.y - s / 2);
        let (i, j) = (fx.div_euclid(s), fy.div_euclid(s));
        let ease = |v: i32| {
            let t = v as f32 / s as f32;
            (t * t * (3.0 - 2.0 * t) * 255.0) as u32
        };
        let (tx, ty) = (ease(fx.rem_euclid(s)), ease(fy.rem_euclid(s)));
        let top = mix(self.cell(i, j), self.cell(i + 1, j), tx);
        let bot = mix(self.cell(i, j + 1), self.cell(i + 1, j + 1), tx);
        mix(top, bot, ty)
    }
}

/// What the painter needs besides the annotation itself.
pub struct Scene<'a> {
    pub fonts: &'a Fonts,
    /// Original pixel at a desktop position.
    pub base: &'a dyn Fn(Point) -> u32,
    /// Everything drawn: what is covered stays covered under a magnifier.
    pub all: &'a [Rc<Annot>],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Grip {
    Move,
    /// Corner or side: bit 0 left, 1 top, 2 right, 3 bottom.
    Edge(u8),
    Start,
    End,
    /// The middle of an arrow.
    Mid,
    /// The magnifier without what it looks at.
    Glass,
}

impl Annot {
    pub fn new(kind: Kind, color: Color, size: f32) -> Annot {
        Annot { kind, color, size, rev: next_rev(), cells: OnceCell::new(), larger: RefCell::default() }
    }

    /// Call after any change.
    pub fn touch(&mut self) {
        self.rev = next_rev();
        self.cells = OnceCell::new();
    }

    fn span(&self) -> Option<(P, P)> {
        match &self.kind {
            Kind::Rect { a, b, .. }
            | Kind::Ellipse { a, b, .. }
            | Kind::Arrow { a, b, .. }
            | Kind::Hide { a, b, .. }
            | Kind::Spotlight { a, b }
            | Kind::Glass { a, b, .. } => Some((*a, *b)),
            _ => None,
        }
    }

    fn span_mut(&mut self) -> Option<(&mut P, &mut P)> {
        match &mut self.kind {
            Kind::Rect { a, b, .. }
            | Kind::Ellipse { a, b, .. }
            | Kind::Arrow { a, b, .. }
            | Kind::Hide { a, b, .. }
            | Kind::Spotlight { a, b }
            | Kind::Glass { a, b, .. } => Some((a, b)),
            _ => None,
        }
    }

    /// Whole-pixel box of a two-point shape.
    pub fn box_of(&self) -> Rect {
        let Some((a, b)) = self.span() else {
            return self.bounds(None);
        };
        Rect::from_corners(pt(a.0.floor() as i32, a.1.floor() as i32), pt(b.0.floor() as i32, b.1.floor() as i32))
    }

    pub fn is_tiny(&self) -> bool {
        match &self.kind {
            Kind::Arrow { a, b, .. } => (a.0 - b.0).hypot(a.1 - b.1) < 4.0,
            Kind::Text { text, .. } => text.trim().is_empty(),
            _ if self.span().is_some() => {
                let b = self.box_of();
                b.w < 4 && b.h < 4
            }
            _ => false,
        }
    }

    pub fn text_lines(&self, fonts: &Fonts) -> Vec<Line> {
        match &self.kind {
            Kind::Text { text, .. } => fonts.wrap(text, self.size, None),
            _ => Vec::new(),
        }
    }

    fn text_box(&self, at: P, fonts: &Fonts) -> Rect {
        let lines = self.text_lines(fonts);
        let w = lines.iter().fold(self.size * 0.3, |a, l| a.max(l.width));
        let h = fonts.metrics(self.size).1 as i32 * lines.len() as i32;
        rect(at.0 as i32, at.1 as i32, w.ceil() as i32 + 1, h)
    }

    pub fn number_radius(&self) -> f32 {
        self.size
    }

    /// Where a magnifier shows its picture.
    pub fn glass(&self) -> Option<Rect> {
        let Kind::Glass { at, .. } = &self.kind else { return None };
        let (b, k) = (self.box_of(), self.size / 10.0);
        let (w, h) = ((b.w as f32 * k) as i32, (b.h as f32 * k) as i32);
        Some(rect((at.0 - w as f32 / 2.0) as i32, (at.1 - h as f32 / 2.0) as i32, w, h))
    }

    /// Width of a magnifier's own lines.
    fn rim(&self) -> f32 {
        (self.glass().map_or(0, |g| g.w.min(g.h)) as f32 * 0.03).clamp(2.0, 5.0)
    }

    /// Put the magnifier next to what it shows, where there is room.
    pub fn place_glass(&mut self, room: Rect) {
        let (Some(g), b) = (self.glass(), self.box_of()) else { return };
        let gap = (b.w.min(b.h) / 3).clamp(12, 60);
        let (x0, x1, x) = (b.x - gap - g.w, b.right() + gap, b.center().x - g.w / 2);
        let (y0, y1, y) = (b.y - gap - g.h, b.bottom() + gap, b.center().y - g.h / 2);
        let spots = [(x1, y1), (x1, y), (x, y1), (x0, y), (x, y0), (x1, y0), (x0, y1), (x0, y0)];
        // The least cut off, then the least in the way of what it shows.
        let bad = |p: &(i32, i32)| {
            let r = rect(p.0, p.1, g.w, g.h).clamp_into(&room);
            r.intersect(&b).area() * 4 + (r.x - p.0).abs() as i64 + (r.y - p.1).abs() as i64
        };
        let p = spots.iter().min_by_key(|p| bad(p)).unwrap();
        let c = rect(p.0, p.1, g.w, g.h).clamp_into(&room).center();
        if let Kind::Glass { at, .. } = &mut self.kind {
            *at = (c.x as f32, c.y as f32);
        }
        self.touch();
    }

    /// Area the annotation paints. Text needs fonts; without them it is empty.
    pub fn bounds(&self, fonts: Option<&Fonts>) -> Rect {
        let w = self.size;
        match &self.kind {
            Kind::Rect { .. } | Kind::Ellipse { .. } => self.box_of().grow((w / 2.0).ceil() as i32 + 1),
            Kind::Hide { .. } | Kind::Spotlight { .. } => self.box_of(),
            Kind::Arrow { a, b, bend, .. } => {
                let m = middle(*a, *b, *bend);
                let (x, y) = ([a.0, b.0, m.0], [a.1, b.1, m.1]);
                let (lo, hi) = (|v: [f32; 3]| v[0].min(v[1]).min(v[2]), |v: [f32; 3]| v[0].max(v[1]).max(v[2]));
                rect_around(lo(x), lo(y), hi(x), hi(y)).grow((w * 3.4 + 6.0) as i32)
            }
            Kind::Glass { .. } => self.box_of().grow(6).union(&self.glass().unwrap_or(Rect::EMPTY).grow(28)),
            Kind::Pen { stroke } | Kind::Marker { stroke } | Kind::HideBrush { stroke, .. } => stroke.mask.r,
            Kind::Text { at, .. } => fonts.map_or(Rect::EMPTY, |f| self.text_box(*at, f).grow((w * 0.4) as i32 + 3)),
            Kind::Number { at, tip, .. } => {
                let r = self.number_radius() + 2.0;
                let c = rect_around(at.0 - r, at.1 - r, at.0 + r, at.1 + r);
                match tip {
                    Some(t) => c.union(&rect_around(t.0 - 2.0, t.1 - 2.0, t.0 + 2.0, t.1 + 2.0)),
                    None => c,
                }
            }
        }
    }

    pub fn paint(&self, c: &mut Canvas, sc: &Scene) {
        let w = self.size;
        match &self.kind {
            Kind::Rect { filled, .. } => {
                let b = self.box_of();
                let h = w / 2.0;
                let (l, t, r, bt) = (b.x as f32, b.y as f32, b.right() as f32, b.bottom() as f32);
                let mut p = Path::new();
                // A touch of rounding on the outside, crisp on the inside.
                let rad = (w * 0.9).min(8.0);
                p.rrect(l - h, t - h, r + h, bt + h, rad, false);
                if !filled && b.w as f32 > w && b.h as f32 > w {
                    p.rrect(l + h, t + h, r - h, bt - h, (rad - w).max(0.0), true);
                }
                c.fill(&p, self.color);
            }
            Kind::Ellipse { filled, .. } => {
                let b = self.box_of();
                let (rx, ry) = (b.w as f32 / 2.0, b.h as f32 / 2.0);
                let (cx, cy) = (b.x as f32 + rx, b.y as f32 + ry);
                let h = w / 2.0;
                let mut p = Path::new();
                p.ellipse(cx, cy, rx + h, ry + h, false);
                if !filled && rx > h && ry > h {
                    p.ellipse(cx, cy, rx - h, ry - h, true);
                }
                c.fill(&p, self.color);
            }
            Kind::Arrow { a, b, bend, head } => {
                let mut p = Path::new();
                if *bend != 0.0 {
                    curved_path(&mut p, *a, *b, *bend, w, *head)
                } else if *head {
                    arrow_path(&mut p, *a, *b, w)
                } else {
                    capsule_path(&mut p, a.0, a.1, b.0, b.1, w / 2.0)
                }
                c.fill(&p, self.color);
            }
            Kind::Pen { stroke } => c.mask(&stroke.mask, 0, 0, self.color),
            Kind::Marker { stroke } => {
                // On paper ink darkens, on a dark screen it has to glow.
                let step = (stroke.pts.len() / 24).max(1);
                let seen = stroke.pts.iter().step_by(step).map(|p| luma((sc.base)(pt(p.0 as i32, p.1 as i32))));
                let (sum, n) = seen.fold((0, 0), |a, l| (a.0 + l, a.1 + 1));
                if n > 0 && sum / n < 100 {
                    c.mask_screen(&stroke.mask, mix(self.color, 0xFF000000, 120));
                } else {
                    c.mask_multiply(&stroke.mask, mix(self.color, 0xFFFFFFFF, 90));
                }
            }
            Kind::Text { at, look, .. } => {
                let lines = self.text_lines(sc.fonts);
                let (base, lh) = sc.fonts.metrics(w);
                let bx = self.text_box(*at, sc.fonts);
                let ink = match look {
                    TextLook::Filled => {
                        let (px, py) = ((w * 0.36) as i32, (w * 0.1) as i32);
                        let plate = rect(bx.x - px, bx.y - py, bx.w + 2 * px, bx.h + 2 * py);
                        c.fill_rrect(plate, w * 0.28, self.color);
                        contrast(self.color)
                    }
                    TextLook::Outlined => {
                        let m = sc.fonts.block_mask(&lines, at.0, at.1 as i32, w);
                        c.mask(&dilate(&m, (w * 0.085).max(1.4)), 0, 0, contrast(self.color));
                        self.color
                    }
                    TextLook::Plain => self.color,
                };
                for (i, l) in lines.iter().enumerate() {
                    sc.fonts.draw(c, l, at.0, at.1 as i32 + i as i32 * lh as i32 + base as i32, w, ink);
                }
            }
            Kind::Number { at, n, tip } => {
                let r = self.number_radius();
                if let Some(t) = tip {
                    let (dx, dy) = (t.0 - at.0, t.1 - at.1);
                    let len = dx.hypot(dy);
                    if len > r {
                        let (nx, ny) = (-dy / len * r * 0.62, dx / len * r * 0.62);
                        let mut p = Path::new();
                        p.polygon(&[(at.0 + nx, at.1 + ny), *t, (at.0 - nx, at.1 - ny)]);
                        c.fill(&p, self.color);
                    }
                }
                c.circle(at.0, at.1, r, self.color);
                let text = n.to_string();
                let px = if text.len() > 2 { r * 0.9 } else { r * 1.2 };
                let b = rect_around(at.0 - r, at.1 - r, at.0 + r, at.1 + r);
                sc.fonts.put_centered(c, &text, b, px, contrast(self.color));
            }
            Kind::Hide { how, .. } => {
                let b = self.box_of();
                if *how == Hide::Solid {
                    return c.fill_rect(b, self.color);
                }
                let v = b.intersect(&c.clip);
                if !v.is_empty() {
                    self.paint_cells(c, b, *how, sc, None);
                }
            }
            Kind::HideBrush { stroke, how } => {
                if *how == Hide::Solid {
                    return c.mask(&stroke.mask, 0, 0, self.color);
                }
                self.paint_cells(c, stroke.mask.r, *how, sc, Some(&stroke.mask));
            }
            Kind::Glass { .. } => self.paint_glass(c, sc),
            // Spotlights act together; the editor dims around all of them at once.
            Kind::Spotlight { .. } => {}
        }
    }

    fn paint_glass(&self, c: &mut Canvas, sc: &Scene) {
        let (Some(g), b) = (self.glass(), self.box_of()) else { return };
        if b.w < 2 || b.h < 2 {
            return;
        }
        let covers = || sc.all.iter().filter(|a| matches!(a.kind, Kind::Hide { .. } | Kind::HideBrush { .. }) && a.bounds(None).intersects(&b));
        let state = covers().fold(self.rev, |h, a| h.wrapping_mul(31) ^ a.rev);
        let fresh = self.larger.borrow().as_ref().is_some_and(|l| l.0 == state);
        if !fresh {
            let mut img = Image::new(b.w, b.h);
            for y in 0..b.h {
                for (x, p) in img.row_mut(y).iter_mut().enumerate() {
                    *p = (sc.base)(pt(b.x + x as i32, b.y + y)) | 0xFF000000;
                }
            }
            let mut under = Canvas::on(&mut img, pt(b.x, b.y));
            covers().for_each(|a| a.paint(&mut under, sc));
            *self.larger.borrow_mut() = Some((state, Rc::new(img.resized(g.w, g.h))));
        }
        let Some((_, img)) = self.larger.borrow().clone() else { return };
        let (rim, rad) = (self.rim(), (g.w.min(g.h) as f32 * 0.08).clamp(4.0, 14.0));
        // Two lines from the sides that face each other.
        let (q, r) = (b.center(), g.center());
        if !g.contains(q) {
            let across = (r.x - q.x).abs() > (r.y - q.y).abs();
            let side = |o: &Rect, near: Point| {
                if across {
                    let x = if near.x > o.center().x { o.right() } else { o.x };
                    [(x, o.y), (x, o.bottom())]
                } else {
                    let y = if near.y > o.center().y { o.bottom() } else { o.y };
                    [(o.x, y), (o.right(), y)]
                }
            };
            for (m, n) in side(&b, r).into_iter().zip(side(&g, q)) {
                c.line(m.0 as f32, m.1 as f32, n.0 as f32, n.1 as f32, rim * 0.6, with_alpha(self.color, 150));
            }
        }
        c.stroke_rrect(b.grow(rim as i32 / 2 + 1), 3.0, rim * 0.7, self.color);
        c.shadow(g, rad, 16.0, 4, 110);
        let mut p = Path::new();
        p.rrect(g.x as f32, g.y as f32, g.right() as f32, g.bottom() as f32, rad, false);
        p.fill(c.clip.intersect(&g), &mut |y, x0, x1, a| {
            let row = &img.row(y - g.y)[(x0 - g.x) as usize..(x1 - g.x) as usize];
            c.blend_row(row, pt(x0, y), a);
        });
        c.stroke_rrect(g, rad, rim, self.color);
    }

    fn paint_cells(&self, c: &mut Canvas, b: Rect, how: Hide, sc: &Scene, mask: Option<&Mask>) {
        let size = (self.size.round() as i32).max(4);
        let cells = self.cells.get_or_init(|| Rc::new(Cells::of(b, size, sc.base)));
        let v = b.intersect(&c.clip);
        let mut line = Image::new(v.w, 1);
        for y in v.y..v.bottom() {
            for (i, p) in line.px.iter_mut().enumerate() {
                let x = v.x + i as i32;
                let a = mask.map_or(255, |m| m.row(y)[(x - m.r.x) as usize]) as u32;
                *p = if a == 0 {
                    0
                } else {
                    let q = if how == Hide::Blur { cells.smooth(x, y) } else { cells.pixel(x, y) };
                    if a == 255 { q } else { crate::canvas::scale_px(q, a) }
                };
            }
            c.blend(&line, pt(v.x, y), 255);
        }
    }

    /// What grabbing the annotation at `p` would do; `slack` is how near is near.
    pub fn hit(&self, p: Point, slack: f32, selected: bool, fonts: &Fonts) -> Option<Grip> {
        let q = fp(p);
        if selected {
            for (g, h) in self.grips() {
                if (q.0 - h.0).abs() <= slack + 2.0 && (q.1 - h.1).abs() <= slack + 2.0 {
                    return Some(g);
                }
            }
        }
        let near = self.size / 2.0 + slack;
        let on = match &self.kind {
            Kind::Rect { filled, .. } => {
                let b = self.box_of();
                let out = b.grow(near as i32);
                out.contains(p) && (*filled || !b.grow(-(near as i32)).contains(p))
            }
            Kind::Ellipse { filled, .. } => {
                let b = self.box_of();
                let (rx, ry) = (b.w as f32 / 2.0, b.h as f32 / 2.0);
                let (dx, dy) = (q.0 - b.x as f32 - rx, q.1 - b.y as f32 - ry);
                let d = |g: f32| {
                    let (x, y) = (dx / (rx + g).max(0.5), dy / (ry + g).max(0.5));
                    x * x + y * y
                };
                d(near) <= 1.0 && (*filled || rx <= near || ry <= near || d(-near) >= 1.0)
            }
            Kind::Arrow { a, b, bend, .. } if *bend == 0.0 => dist(q, *a, *b) <= near + 2.0,
            Kind::Arrow { a, b, bend, .. } => {
                let pts = curve_points(*a, *b, *bend);
                pts.windows(2).any(|w| dist(q, w[0], w[1]) <= near + 2.0)
            }
            Kind::Glass { .. } => {
                if self.glass().is_some_and(|g| g.contains(p)) {
                    return Some(Grip::Glass);
                }
                self.box_of().grow(slack as i32).contains(p)
            }
            Kind::Pen { stroke } | Kind::Marker { stroke } | Kind::HideBrush { stroke, .. } => {
                stroke.mask.r.grow(slack as i32).contains(p)
                    && (stroke.pts.len() == 1 && dist(q, stroke.pts[0], stroke.pts[0]) <= near
                        || stroke.pts.windows(2).any(|w| dist(q, w[0], w[1]) <= near))
            }
            Kind::Text { at, .. } => self.text_box(*at, fonts).grow(slack as i32).contains(p),
            Kind::Number { at, .. } => (q.0 - at.0).hypot(q.1 - at.1) <= self.number_radius() + 1.0,
            Kind::Hide { .. } => self.box_of().contains(p),
            Kind::Spotlight { .. } => {
                let b = self.box_of();
                b.grow(slack as i32).contains(p) && !b.grow(-(slack as i32) - 2).contains(p)
            }
        };
        on.then_some(Grip::Move)
    }

    /// Handles shown while selected.
    pub fn grips(&self) -> Vec<(Grip, P)> {
        match &self.kind {
            Kind::Arrow { a, b, bend, .. } => vec![(Grip::Start, *a), (Grip::End, *b), (Grip::Mid, middle(*a, *b, *bend))],
            Kind::Number { tip: Some(t), .. } => vec![(Grip::End, *t)],
            Kind::Rect { .. } | Kind::Ellipse { .. } | Kind::Hide { .. } | Kind::Spotlight { .. } | Kind::Glass { .. } => box_grips(self.box_of()),
            _ => Vec::new(),
        }
    }

    pub fn shift(&mut self, dx: f32, dy: f32) {
        let mv = |p: &mut P| *p = (p.0 + dx, p.1 + dy);
        if let Some((a, b)) = self.span_mut() {
            mv(a);
            mv(b);
            if let Kind::Glass { at, .. } = &mut self.kind {
                mv(at);
            }
        } else {
            match &mut self.kind {
                Kind::Text { at, .. } => mv(at),
                Kind::Number { at, tip, .. } => {
                    mv(at);
                    if let Some(t) = tip {
                        mv(t);
                    }
                }
                Kind::Pen { stroke } | Kind::Marker { stroke } | Kind::HideBrush { stroke, .. } => {
                    let s = Rc::make_mut(stroke);
                    s.mask.r = s.mask.r.offset(dx as i32, dy as i32);
                    s.pts.iter_mut().for_each(mv);
                }
                _ => {}
            }
        }
        self.touch();
    }

    /// Move a magnifier away from what it shows.
    pub fn shift_glass(&mut self, dx: f32, dy: f32) {
        if let Kind::Glass { at, .. } = &mut self.kind {
            *at = (at.0 + dx, at.1 + dy);
        }
        self.touch();
    }

    /// Follow the picture when it is turned or mirrored. Letters stay upright.
    pub fn map(&mut self, f: impl Fn(P) -> P, fonts: &Fonts) {
        let whole = self.bounds(Some(fonts));
        if let Some((a, b)) = self.span_mut() {
            (*a, *b) = (f(*a), f(*b));
        }
        // A mirrored curve bends the other way.
        let turned = {
            let (o, x, y) = (f((0.0, 0.0)), f((1.0, 0.0)), f((0.0, 1.0)));
            (x.0 - o.0) * (y.1 - o.1) - (x.1 - o.1) * (y.0 - o.0)
        };
        match &mut self.kind {
            Kind::Arrow { bend, .. } => *bend *= turned.signum(),
            Kind::Glass { at, .. } => *at = f(*at),
            Kind::Number { at, tip, .. } => {
                *at = f(*at);
                *tip = tip.map(&f);
            }
            Kind::Text { at, .. } => {
                let (w, h) = (whole.w as f32 / 2.0, whole.h as f32 / 2.0);
                let c = f((whole.x as f32 + w, whole.y as f32 + h));
                *at = ((c.0 - w + at.0 - whole.x as f32).round(), (c.1 - h + at.1 - whole.y as f32).round());
            }
            Kind::Pen { stroke } | Kind::Marker { stroke } => {
                *stroke = Rc::new(Stroke::through(stroke.pts.iter().map(|p| f(*p)).collect(), self.size / 2.0));
            }
            Kind::HideBrush { stroke, .. } => {
                *stroke = Rc::new(Stroke::through(stroke.pts.iter().map(|p| f(*p)).collect(), self.size * 1.4));
            }
            _ => {}
        }
        self.touch();
    }

    /// Drag a handle to `to`. `start` is the box when the drag began.
    pub fn pull(&mut self, g: Grip, start: Rect, to: Point, square: bool) {
        match g {
            Grip::Move | Grip::Glass => {}
            Grip::Mid => {
                if let Kind::Arrow { a, b, bend, .. } = &mut self.kind {
                    let (dx, dy, q) = (b.0 - a.0, b.1 - a.1, fp(to));
                    let len2 = (dx * dx + dy * dy).max(1.0);
                    let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                    *bend = (((q.0 - mx) * -dy + (q.1 - my) * dx) / len2).clamp(-1.5, 1.5);
                    if bend.abs() < 0.03 {
                        *bend = 0.0;
                    }
                }
            }
            Grip::Start | Grip::End => {
                let mut q = fp(to);
                if let Some((a, b)) = self.span_mut() {
                    let fixed = if g == Grip::Start { *b } else { *a };
                    if square {
                        q = snap_angle(fixed, q);
                    }
                    *if g == Grip::Start { a } else { b } = q;
                } else if let Kind::Number { tip, .. } = &mut self.kind {
                    *tip = Some(q);
                }
            }
            Grip::Edge(side) => {
                let r = pull_box(start, side, to, square);
                if let Some((a, b)) = self.span_mut() {
                    *a = fp(pt(r.x, r.y));
                    *b = fp(pt(r.right() - 1, r.bottom() - 1));
                }
            }
        }
        self.touch();
    }

    pub fn set_size(&mut self, size: f32) {
        self.size = size;
        let radius = size / 2.0;
        if let Kind::Pen { stroke } | Kind::Marker { stroke } = &mut self.kind {
            *stroke = Rc::new(Stroke::through(stroke.pts.clone(), radius));
        }
        self.touch();
    }
}

pub fn box_grips(b: Rect) -> Vec<(Grip, P)> {
    let (l, t, r, bt) = (b.x as f32, b.y as f32, b.right() as f32, b.bottom() as f32);
    let (cx, cy) = ((l + r) / 2.0, (t + bt) / 2.0);
    vec![
        (Grip::Edge(1 | 2), (l, t)),
        (Grip::Edge(4 | 2), (r, t)),
        (Grip::Edge(1 | 8), (l, bt)),
        (Grip::Edge(4 | 8), (r, bt)),
        (Grip::Edge(2), (cx, t)),
        (Grip::Edge(8), (cx, bt)),
        (Grip::Edge(1), (l, cy)),
        (Grip::Edge(4), (r, cy)),
    ]
}

/// Move the named sides of `r` to the pointer; crossing over flips the box.
pub fn pull_box(r: Rect, side: u8, to: Point, square: bool) -> Rect {
    let (mut l, mut t, mut rr, mut b) = (r.x, r.y, r.right() - 1, r.bottom() - 1);
    if side & 1 != 0 {
        l = to.x;
    }
    if side & 2 != 0 {
        t = to.y;
    }
    if side & 4 != 0 {
        rr = to.x;
    }
    if side & 8 != 0 {
        b = to.y;
    }
    if square && side.count_ones() == 2 {
        // Keep the original proportions.
        let (w, h) = ((rr - l).abs() + 1, (b - t).abs() + 1);
        let k = (w as f32 / r.w as f32).max(h as f32 / r.h as f32);
        let (w, h) = ((r.w as f32 * k) as i32 - 1, (r.h as f32 * k) as i32 - 1);
        if side & 1 != 0 {
            l = rr - w
        } else {
            rr = l + w
        }
        if side & 2 != 0 { t = b - h } else { b = t + h }
    }
    Rect::from_corners(pt(l, t), pt(rr, b))
}

/// Nearest multiple of 45 degrees.
pub fn snap_angle(from: P, to: P) -> P {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len = dx.hypot(dy);
    let step = std::f32::consts::FRAC_PI_4;
    let a = (dy.atan2(dx) / step).round() * step;
    (from.0 + len * a.cos(), from.1 + len * a.sin())
}

/// Second corner that makes a square with the first.
pub fn snap_square(from: P, to: P) -> P {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let d = dx.abs().max(dy.abs());
    (from.0 + d.copysign(dx), from.1 + d.copysign(dy))
}

fn dist(p: P, a: P, b: P) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    (p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t)
}

/// Tapered arrow in one piece: thin at the tail, full at a swept-back head.
fn arrow_path(p: &mut Path, a: P, b: P, w: f32) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy).max(0.01);
    let (ux, uy) = (dx / len, dy / len);
    let head = (w * 3.6 + 6.0).min(len);
    let wing = head * 0.56;
    let (tail, neck) = (w * 0.3, (w * 0.62 + 0.4).min(wing * 0.7));
    let at = |along: f32, side: f32| (a.0 + ux * along - uy * side, a.1 + uy * along + ux * side);
    let notch = len - head * 0.8;
    let pts = [at(0.0, -tail), at(notch, -neck), at(len - head, -wing), b, at(len - head, wing), at(notch, neck), at(0.0, tail)];
    p.polygon(&pts);
    p.ellipse(a.0, a.1, tail, tail, polygon_sign(&pts) < 0.0);
}

/// Where the middle handle of an arrow sits.
fn middle(a: P, b: P, bend: f32) -> P {
    ((a.0 + b.0) / 2.0 - (b.1 - a.1) * bend, (a.1 + b.1) / 2.0 + (b.0 - a.0) * bend)
}

fn curve_points(a: P, b: P, bend: f32) -> Vec<P> {
    let m = middle(a, b, bend);
    let c = (2.0 * m.0 - (a.0 + b.0) / 2.0, 2.0 * m.1 - (a.1 + b.1) / 2.0);
    let at = |t: f32| {
        let u = 1.0 - t;
        (u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0, u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1)
    };
    (0..=32).map(|i| at(i as f32 / 32.0)).collect()
}

/// The same arrow along a curve.
fn curved_path(p: &mut Path, a: P, b: P, bend: f32, w: f32, head: bool) {
    let pts = curve_points(a, b, bend);
    let steps: Vec<f32> = pts.windows(2).map(|q| (q[1].0 - q[0].0).hypot(q[1].1 - q[0].1)).collect();
    let len: f32 = steps.iter().sum::<f32>().max(0.01);
    let size = if head { (w * 3.6 + 6.0).min(len) } else { 0.0 };
    let wing = size * 0.56;
    let (tail, neck) = if head { (w * 0.3, (w * 0.62 + 0.4).min(wing * 0.7)) } else { (w / 2.0, w / 2.0) };
    let notch = len - size * 0.8;
    // Both sides of the shaft, up to where the head begins.
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let (mut gone, mut last) = (0.0, (pts[0], (0.0, 0.0)));
    for (i, q) in pts.windows(2).enumerate() {
        let l = steps[i].max(1e-3);
        let n = ((q[1].1 - q[0].1) / l, -(q[1].0 - q[0].0) / l);
        let mut add = |o: P, at: f32| {
            let h = tail + (neck - tail) * (at / notch.max(0.01)).min(1.0);
            left.push((o.0 + n.0 * h, o.1 + n.1 * h));
            right.push((o.0 - n.0 * h, o.1 - n.1 * h));
            last = (o, n);
        };
        add(q[0], gone);
        if gone + l >= notch {
            let t = ((notch - gone) / l).clamp(0.0, 1.0);
            add((q[0].0 + (q[1].0 - q[0].0) * t, q[0].1 + (q[1].1 - q[0].1) * t), notch);
            break;
        }
        gone += l;
    }
    let mut all = left;
    if head {
        // The head points the way the curve arrives.
        let (dx, dy) = (b.0 - last.0.0, b.1 - last.0.1);
        let d = dx.hypot(dy).max(0.01);
        let (ux, uy) = (dx / d, dy / d);
        let back = (b.0 - ux * size, b.1 - uy * size);
        all.extend([(back.0 + uy * wing, back.1 - ux * wing), b, (back.0 - uy * wing, back.1 + ux * wing)]);
    }
    all.extend(right.into_iter().rev());
    p.polygon(&all);
    let turn = polygon_sign(&all) < 0.0;
    p.ellipse(a.0, a.1, tail, tail, turn);
    if !head {
        p.ellipse(b.0, b.1, neck, neck, turn);
    }
}

fn polygon_sign(p: &[P]) -> f32 {
    (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum()
}

pub fn highlight_preview(c: Color) -> Color {
    with_alpha(mix(c, 0xFFFFFFFF, 90), 200)
}
