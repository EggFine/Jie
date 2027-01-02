//! Text with the fonts the system already has: no font is shipped, and font
//! files are mapped rather than read, so CJK fonts cost no memory until used.

use crate::canvas::{Canvas, Color, Mask, Path, premul, scale_px};
use crate::geom::{Rect, rect};
use crate::image::Image;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use ttf_parser::{Face, GlyphId, OutlineBuilder, RgbaColor, colr};

#[derive(Clone)]
enum Drawn {
    Mask(Rc<Mask>),
    Color(Rc<Image>, i32, i32),
    Blank,
}

type Key = (u8, u16, u32, u8);

/// The fonts in order of preference; a character uses the first that has it.
pub struct Fonts {
    faces: Vec<Face<'static>>,
    cache: RefCell<HashMap<Key, Drawn>>,
}

#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    face: u8,
    id: u16,
    /// Left edge of the glyph's cell, from the start of the line.
    pub x: f32,
    pub advance: f32,
    /// Byte position in the source text.
    pub at: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Line {
    pub glyphs: Vec<Glyph>,
    pub width: f32,
    /// Byte range of the line in the source text.
    pub start: usize,
    pub end: usize,
}

impl Line {
    /// Horizontal position of the caret before byte `at`.
    pub fn caret_x(&self, at: usize) -> f32 {
        self.glyphs.iter().find(|g| g.at >= at).map_or(self.width, |g| g.x)
    }

    pub fn byte_at(&self, x: f32) -> usize {
        self.glyphs.iter().find(|g| x < g.x + g.advance / 2.0).map_or(self.end, |g| g.at)
    }
}

impl Fonts {
    /// `files` holds (font data, index inside a collection).
    pub fn new(files: impl IntoIterator<Item = (&'static [u8], u32)>) -> Fonts {
        let faces = files.into_iter().filter_map(|(d, i)| Face::parse(d, i).ok()).collect();
        Fonts { faces, cache: RefCell::default() }
    }

    /// Drop the drawn letters kept for speed.
    pub fn forget(&self) {
        self.cache.take();
    }

    pub fn len(&self) -> usize {
        self.faces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    fn find(&self, c: char) -> Option<(u8, u16)> {
        let usable = |i: usize| -> Option<(u8, u16)> {
            let id = self.faces[i].glyph_index(c)?;
            (id.0 != 0).then_some((i as u8, id.0))
        };
        // Emoji go to a colour font even when a text font has a plain glyph.
        if is_emoji(c) {
            for (i, f) in self.faces.iter().enumerate() {
                let t = f.tables();
                if (t.cbdt.is_some() || t.sbix.is_some() || t.colr.is_some())
                    && let Some(hit) = usable(i)
                {
                    return Some(hit);
                }
            }
        }
        (0..self.faces.len()).find_map(usable)
    }

    /// Distance from the top of a line to its baseline, and the line height.
    pub fn metrics(&self, px: f32) -> (f32, f32) {
        let (mut asc, mut desc) = (px * 0.88, px * 0.22);
        if let Some(f) = self.faces.first() {
            let k = px / f.units_per_em() as f32;
            asc = f.ascender() as f32 * k;
            desc = -(f.descender() as f32) * k;
        }
        let h = (px * 1.4).round();
        // Centre the font's own box inside an even line height.
        (((h - asc - desc) / 2.0 + asc).round(), h)
    }

    pub fn line(&self, text: &str, px: f32) -> Line {
        let mut out = Line { end: text.len(), ..Line::default() };
        let mut x = 0.0;
        let mut prev: Option<(u8, u16)> = None;
        for (at, c) in text.char_indices() {
            if matches!(c, '\u{FE0E}' | '\u{FE0F}' | '\u{200D}') || c.is_control() && c != '\t' {
                continue;
            }
            let hit = self.find(if c == '\t' { ' ' } else { c }).or_else(|| self.find('\u{25A1}')).or_else(|| self.find('?'));
            let Some((face, id)) = hit else { continue };
            let f = &self.faces[face as usize];
            let k = px / f.units_per_em() as f32;
            if let Some((pf, pid)) = prev
                && pf == face
                && let Some(kern) = kern(f, pid, id)
            {
                x += kern as f32 * k;
            }
            let mut adv = f.glyph_hor_advance(GlyphId(id)).unwrap_or(0) as f32 * k;
            if c == '\t' {
                adv *= 4.0;
            }
            out.glyphs.push(Glyph { face, id, x, advance: adv, at });
            x += adv;
            prev = Some((face, id));
        }
        out.width = x;
        out
    }

    pub fn width(&self, text: &str, px: f32) -> f32 {
        self.line(text, px).width
    }

    /// Break at newlines and, when `max` is given, where the text would overflow.
    pub fn wrap(&self, text: &str, px: f32, max: Option<f32>) -> Vec<Line> {
        let mut out = Vec::new();
        let mut base = 0;
        for part in text.split('\n') {
            let whole = self.line(part, px);
            let shift = |mut l: Line| {
                l.start += base;
                l.end += base;
                for g in &mut l.glyphs {
                    g.at += base;
                }
                l
            };
            match max {
                Some(max) if whole.width > max => {
                    let (mut from, mut last_space) = (0usize, None);
                    let mut i = 0;
                    while i < whole.glyphs.len() {
                        let g = whole.glyphs[i];
                        let c = part[g.at..].chars().next().unwrap_or(' ');
                        if g.x + g.advance - whole.glyphs[from].x > max && i > from && c != ' ' {
                            let cut = match last_space {
                                Some(s) if s > from && c.is_ascii_alphanumeric() => s,
                                _ => i,
                            };
                            out.push(shift(slice(&whole, from, cut)));
                            from = cut;
                            i = cut;
                            last_space = None;
                            continue;
                        }
                        if c == ' ' || !c.is_ascii_alphanumeric() {
                            last_space = Some(i + 1);
                        }
                        i += 1;
                    }
                    out.push(shift(slice(&whole, from, whole.glyphs.len())));
                }
                _ => out.push(shift(whole)),
            }
            base += part.len() + 1;
        }
        out
    }

    fn drawn(&self, g: &Glyph, px: f32, sub: u8) -> Drawn {
        let key = (g.face, g.id, (px * 16.0) as u32, sub);
        if let Some(d) = self.cache.borrow().get(&key) {
            return d.clone();
        }
        let d = self.render(g, px, sub as f32 / 4.0);
        let mut cache = self.cache.borrow_mut();
        if cache.len() > 2000 {
            cache.clear();
        }
        cache.insert(key, d.clone());
        d
    }

    fn render(&self, g: &Glyph, px: f32, dx: f32) -> Drawn {
        let f = &self.faces[g.face as usize];
        let id = GlyphId(g.id);
        let k = px / f.units_per_em() as f32;
        if let Some(img) = f.glyph_raster_image(id, px.ceil() as u16)
            && img.format == ttf_parser::RasterImageFormat::PNG
            && let Ok(pic) = crate::codec::decode_png(img.data)
        {
            let s = px / img.pixels_per_em as f32;
            let (w, h) = ((img.width as f32 * s).round() as i32, (img.height as f32 * s).round() as i32);
            let top = -((img.y as f32 + img.height as f32) * s).round() as i32;
            return Drawn::Color(Rc::new(pic.resized(w, h)), (img.x as f32 * s).round() as i32, top);
        }
        if f.is_color_glyph(id) {
            let size = (px * 1.5).ceil() as i32;
            let mut img = Image::new(size, size);
            let origin = crate::geom::pt(0, -(px * 1.15).ceil() as i32);
            let mut p = ColorPainter { face: f, canvas: Canvas::on(&mut img, origin), k, outline: Path::new() };
            if f.paint_color_glyph(id, 0, RgbaColor::new(0, 0, 0, 255), &mut p).is_some() {
                return Drawn::Color(Rc::new(img), origin.x, origin.y);
            }
        }
        let mut o = Outline { path: Path::new(), k, dx };
        if f.outline_glyph(id, &mut o).is_none() {
            return Drawn::Blank;
        }
        o.path.close();
        Drawn::Mask(Rc::new(o.path.to_mask()))
    }

    /// Draw a laid-out line with its baseline at `y`.
    pub fn draw(&self, c: &mut Canvas, line: &Line, x: f32, y: i32, px: f32, color: Color) {
        let x0 = line.glyphs.first().map_or(0.0, |g| g.x);
        for g in &line.glyphs {
            let gx = x + g.x - x0;
            let cell = rect(gx as i32 - px as i32, y - 2 * px as i32, 3 * px as i32 + 2, 3 * px as i32);
            if !c.sees(cell) {
                continue;
            }
            let whole = gx.floor();
            let sub = ((gx - whole) * 4.0) as u8;
            match self.drawn(g, px, sub) {
                Drawn::Mask(m) => c.mask(&m, whole as i32, y, color),
                Drawn::Color(img, dx, dy) => c.blend(&img, crate::geom::pt(whole as i32 + dx, y + dy), color >> 24),
                Drawn::Blank => {}
            }
        }
    }

    /// Single line: top-left corner in, width out.
    pub fn put(&self, c: &mut Canvas, text: &str, x: f32, top: i32, px: f32, color: Color) -> f32 {
        let l = self.line(text, px);
        self.draw(c, &l, x, top + self.metrics(px).0 as i32, px, color);
        l.width
    }

    /// Single line centred inside `r`.
    /// Cut short with an ellipsis where it would be wider than `w`.
    pub fn fit(&self, text: &str, w: f32, px: f32) -> String {
        if self.width(text, px) <= w {
            return text.to_string();
        }
        let l = self.line(text, px);
        let end = l.glyphs.iter().find(|g| g.x + g.advance > w - px).map_or(text.len(), |g| g.at);
        format!("{}…", &text[..end])
    }

    pub fn put_centered(&self, c: &mut Canvas, text: &str, r: Rect, px: f32, color: Color) {
        let l = self.line(text, px);
        let (base, h) = self.metrics(px);
        let x = r.x as f32 + (r.w as f32 - l.width) / 2.0;
        let y = r.y + (r.h - h as i32) / 2 + base as i32;
        self.draw(c, &l, x, y, px, color);
    }

    /// Coverage of a whole text block, for outlined lettering.
    pub fn block_mask(&self, lines: &[Line], x: f32, top: i32, px: f32) -> Mask {
        let (base, h) = self.metrics(px);
        let w = lines.iter().fold(0.0f32, |a, l| a.max(l.width));
        let r = rect(x as i32, top, w.ceil() as i32 + 2, h as i32 * lines.len() as i32).grow(px as i32 / 2 + 2);
        let mut img = Image::new(r.w, r.h);
        let mut c = Canvas::on(&mut img, crate::geom::pt(r.x, r.y));
        for (i, l) in lines.iter().enumerate() {
            self.draw(&mut c, l, x, top + i as i32 * h as i32 + base as i32, px, 0xFFFF_FFFF);
        }
        Mask { r, a: img.px.iter().map(|p| (p >> 24) as u8).collect() }
    }
}

fn slice(l: &Line, from: usize, to: usize) -> Line {
    let gs = &l.glyphs[from..to];
    let x0 = gs.first().map_or(0.0, |g| g.x);
    let glyphs: Vec<Glyph> = gs.iter().map(|g| Glyph { x: g.x - x0, ..*g }).collect();
    Line {
        width: glyphs.last().map_or(0.0, |g| g.x + g.advance),
        start: gs.first().map_or(l.start, |g| g.at),
        end: l.glyphs.get(to).map_or(l.end, |g| g.at),
        glyphs,
    }
}

fn kern(f: &Face, a: u16, b: u16) -> Option<i16> {
    let t = f.tables().kern?;
    t.subtables.into_iter().filter(|s| s.horizontal && !s.variable).find_map(|s| s.glyphs_kerning(GlyphId(a), GlyphId(b)))
}

pub fn is_emoji(c: char) -> bool {
    matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B50 | 0x2B55 | 0x231A..=0x231B | 0x23E9..=0x23FA)
}

struct Outline {
    path: Path,
    k: f32,
    dx: f32,
}

impl Outline {
    fn p(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.k + self.dx, -y * self.k)
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.p(x, y);
        self.path.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.p(x, y);
        self.path.line_to(x, y);
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        let ((a, b), (x, y)) = (self.p(a, b), self.p(x, y));
        self.path.quad_to(a, b, x, y);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        let ((a, b), (c, d), (x, y)) = (self.p(a, b), self.p(c, d), self.p(x, y));
        self.path.cubic_to(a, b, c, d, x, y);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

/// Colour-layer glyphs (Segoe UI Emoji): flat layers, gradients by first stop.
struct ColorPainter<'a, 'b> {
    face: &'a Face<'static>,
    canvas: Canvas<'b>,
    k: f32,
    outline: Path,
}

impl<'a> colr::Painter<'a> for ColorPainter<'a, '_> {
    fn outline_glyph(&mut self, id: GlyphId) {
        let mut o = Outline { path: Path::new(), k: self.k, dx: 0.0 };
        self.face.outline_glyph(id, &mut o);
        o.path.close();
        self.outline = o.path;
    }
    fn paint(&mut self, paint: colr::Paint<'a>) {
        let c = match paint {
            colr::Paint::Solid(c) => Some(c),
            colr::Paint::LinearGradient(g) => g.stops(0).next().map(|s| s.color),
            colr::Paint::RadialGradient(g) => g.stops(0).next().map(|s| s.color),
            colr::Paint::SweepGradient(g) => g.stops(0).next().map(|s| s.color),
        };
        if let Some(c) = c {
            let argb = (c.alpha as u32) << 24 | (c.red as u32) << 16 | (c.green as u32) << 8 | c.blue as u32;
            self.canvas.fill(&self.outline, argb);
        }
    }
    fn push_clip(&mut self) {}
    fn push_clip_box(&mut self, _: colr::ClipBox) {}
    fn pop_clip(&mut self) {}
    fn push_layer(&mut self, _: colr::CompositeMode) {}
    fn pop_layer(&mut self) {}
    fn push_transform(&mut self, _: ttf_parser::Transform) {}
    fn pop_transform(&mut self) {}
}

/// Thicken a coverage mask by `r` pixels: the outline behind lettering.
pub fn dilate(m: &Mask, r: f32) -> Mask {
    let n = r.ceil() as i32;
    let mut out = Mask::new(m.r.grow(n));
    for dy in -n..=n {
        for dx in -n..=n {
            let d = ((dx * dx + dy * dy) as f32).sqrt();
            let k = ((r + 0.5 - d).clamp(0.0, 1.0) * 256.0) as u32;
            if k == 0 {
                continue;
            }
            for y in 0..m.r.h {
                let s = &m.a[(y * m.r.w) as usize..((y + 1) * m.r.w) as usize];
                let o = ((y + n + dy) * out.r.w + n + dx) as usize;
                for (d, &a) in out.a[o..o + s.len()].iter_mut().zip(s) {
                    *d = (*d).max(((a as u32 * k) >> 8) as u8);
                }
            }
        }
    }
    out
}

/// Blend helper for callers that hold a premultiplied pixel and a coverage.
pub fn tint(c: Color, a: u8) -> u32 {
    scale_px(premul(c), a as u32)
}
