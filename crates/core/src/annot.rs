//! Everything that can be drawn on a screenshot. Annotations stay objects until
//! the picture is exported, so any of them can be moved, resized, recoloured or
//! deleted at any time.

use crate::canvas::{Canvas, Color, Mask, Path, capsule_path, mix, rect_around, with_alpha};
use crate::geom::{Point, Rect, pt, rect};
use crate::image::{Image, luma};
use crate::text::{Fonts, Line, dilate};
use crate::ui::contrast;
use std::cell::OnceCell;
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
    Rect { a: P, b: P, filled: bool },
    Ellipse { a: P, b: P, filled: bool },
    Arrow { a: P, b: P, head: bool },
    Pen { stroke: Rc<Stroke> },
    Marker { stroke: Rc<Stroke> },
    Text { at: P, text: String, look: TextLook },
    Number { at: P, n: u32, tip: Option<P> },
    Hide { a: P, b: P, how: Hide },
    HideBrush { stroke: Rc<Stroke>, how: Hide },
    Spotlight { a: P, b: P },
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
            let q = (
                u * u * a.0 + 2.0 * u * t * c.0 + t * t * end.0,
                u * u * a.1 + 2.0 * u * t * c.1 + t * t * end.1,
            );
            self.mask.capsule(from.0, from.1, q.0, q.1, radius);
            self.pts.push(q);
            from = q;
        }
        self.mid = end;
        let m = radius + 2.0;
        rect_around(
            a.0.min(c.0).min(end.0) - m,
            a.1.min(c.1).min(end.1) - m,
            a.0.max(c.0).max(end.0) + m,
            a.1.max(c.1).max(end.1) + m,
        )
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

    fn through(pts: Vec<P>, radius: f32) -> Stroke {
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
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Grip {
    Move,
    /// Corner or side: bit 0 left, 1 top, 2 right, 3 bottom.
    Edge(u8),
    Start,
    End,
}

impl Annot {
    pub fn new(kind: Kind, color: Color, size: f32) -> Annot {
        Annot { kind, color, size, rev: next_rev(), cells: OnceCell::new() }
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
            | Kind::Spotlight { a, b } => Some((*a, *b)),
            _ => None,
        }
    }

    fn span_mut(&mut self) -> Option<(&mut P, &mut P)> {
        match &mut self.kind {
            Kind::Rect { a, b, .. }
            | Kind::Ellipse { a, b, .. }
            | Kind::Arrow { a, b, .. }
            | Kind::Hide { a, b, .. }
            | Kind::Spotlight { a, b } => Some((a, b)),
            _ => None,
        }
    }

    /// Whole-pixel box of a two-point shape.
    pub fn box_of(&self) -> Rect {
        let Some((a, b)) = self.span() else { return self.bounds(None) };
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

    /// Area the annotation paints. Text needs fonts; without them it is empty.
    pub fn bounds(&self, fonts: Option<&Fonts>) -> Rect {
        let w = self.size;
        match &self.kind {
            Kind::Rect { .. } | Kind::Ellipse { .. } => self.box_of().grow((w / 2.0).ceil() as i32 + 1),
            Kind::Hide { .. } | Kind::Spotlight { .. } => self.box_of(),
            Kind::Arrow { a, b, .. } => {
                rect_around(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)).grow((w * 3.4 + 6.0) as i32)
            }
            Kind::Pen { stroke } | Kind::Marker { stroke } | Kind::HideBrush { stroke, .. } => stroke.mask.r,
            Kind::Text { at, .. } => {
                fonts.map_or(Rect::EMPTY, |f| self.text_box(*at, f).grow((w * 0.4) as i32 + 3))
            }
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
            Kind::Arrow { a, b, head } => {
                let mut p = Path::new();
                if *head { arrow_path(&mut p, *a, *b, w) } else { capsule_path(&mut p, a.0, a.1, b.0, b.1, w / 2.0) }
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
            // Spotlights act together; the editor dims around all of them at once.
            Kind::Spotlight { .. } => {}
        }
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
            Kind::Arrow { a, b, .. } => dist(q, *a, *b) <= near + 2.0,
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
            Kind::Arrow { a, b, .. } => vec![(Grip::Start, *a), (Grip::End, *b)],
            Kind::Number { tip: Some(t), .. } => vec![(Grip::End, *t)],
            Kind::Rect { .. } | Kind::Ellipse { .. } | Kind::Hide { .. } | Kind::Spotlight { .. } => box_grips(self.box_of()),
            _ => Vec::new(),
        }
    }

    pub fn shift(&mut self, dx: f32, dy: f32) {
        let mv = |p: &mut P| *p = (p.0 + dx, p.1 + dy);
        if let Some((a, b)) = self.span_mut() {
            mv(a);
            mv(b);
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

    /// Drag a handle to `to`. `start` is the box when the drag began.
    pub fn pull(&mut self, g: Grip, start: Rect, to: Point, square: bool) {
        match g {
            Grip::Move => {}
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
        if side & 1 != 0 { l = rr - w } else { rr = l + w }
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
    let pts = [
        at(0.0, -tail),
        at(notch, -neck),
        at(len - head, -wing),
        b,
        at(len - head, wing),
        at(notch, neck),
        at(0.0, tail),
    ];
    p.polygon(&pts);
    p.ellipse(a.0, a.1, tail, tail, polygon_sign(&pts) < 0.0);
}

fn polygon_sign(p: &[P]) -> f32 {
    (0..p.len()).map(|i| {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        a.0 * b.1 - b.0 * a.1
    }).sum()
}

pub fn highlight_preview(c: Color) -> Color {
    with_alpha(mix(c, 0xFFFFFFFF, 90), 200)
}
