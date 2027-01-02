//! What leaves the editor: the finished picture, and what the history keeps.

use super::*;
use crate::look::{ends_of, tone_of};
use crate::marks;

/// A finished area as the history keeps it.
pub struct Kept {
    /// With everything drawn on it, without the look around it.
    pub pic: Image,
    /// The drawings, as text.
    pub marks: String,
    /// What is under them; see-through where nothing was drawn.
    pub under: Option<Image>,
}

impl Editor {
    fn look_on(&self) -> bool {
        !self.look.is_plain() && !self.choosing && self.quick.is_none() && self.areas.is_empty() && self.out.is_none()
    }

    /// Without the drawings, so that the backdrop stays as it was seen.
    fn tone_in(&self, r: Rect) -> Color {
        tone_of(r, &|p| self.base_at(p))
    }

    /// Both ends of the blend that goes with the picture.
    pub(super) fn tone(&self) -> (Color, Color) {
        ends_of(self.tone_in(self.sel))
    }

    pub(super) fn look_rect(&self) -> Option<Rect> {
        // Bare corners show what is outside, and that is the same wherever the frame is.
        self.look_on().then(|| self.look.outer(self.sel, self.scale()))
    }

    pub(super) fn paint_look(&self, c: &mut Canvas) {
        if let Some(r) = self.look_rect()
            && c.sees(r)
        {
            let bare = |c: &mut Canvas, r: Rect| {
                let r = r.intersect(&c.clip);
                for s in &self.shots {
                    c.with_clip(r, |c| c.blit(&s.img, pt(s.rect.x, s.rect.y)));
                }
                c.dim(r, KEEP);
            };
            self.look.paint(c, self.sel, self.scale(), self.tone_in(self.sel), self.paper.as_deref(), &bare, &self.fonts);
        }
    }

    /// `old`: without a translation, if there is one.
    fn lay_base(&self, c: &mut Canvas, r: Rect, old: bool) {
        c.clear(r, 0xFF000000);
        let was = self.talk.as_ref().filter(|_| old).map(|t| t.was());
        for (i, s) in self.shots.iter().enumerate() {
            c.blit(was.map_or(&s.img, |w| &w[i]), pt(s.rect.x, s.rect.y));
        }
    }

    /// One area with everything drawn on it.
    fn flat(&self, r: Rect) -> Image {
        let new = self.flat_of(r, false);
        if !self.talk.as_ref().is_some_and(|t| t.is_both()) {
            return new;
        }
        // The original goes first, where reading starts; tall ones side by side.
        let old = self.flat_of(r, true);
        let gap = (10.0 * self.scale()) as i32;
        let beside = r.w <= r.h * 2;
        let (w, h) = if beside { (r.w * 2 + gap, r.h) } else { (r.w, r.h * 2 + gap) };
        let mut all = Image::filled(w, h, 0xFFFFFFFF);
        all.blit(&old, 0, 0);
        if beside {
            all.blit(&new, r.w + gap, 0)
        } else {
            all.blit(&new, 0, r.h + gap)
        }
        all
    }

    pub(super) fn flat_of(&self, r: Rect, old: bool) -> Image {
        let mut img = Image::new(r.w, r.h);
        let mut c = Canvas::on(&mut img, pt(r.x, r.y));
        self.lay_base(&mut c, r, old);
        self.paint_drawings(&mut c, false);
        img
    }

    /// Dress the picture of `r`, or of several areas.
    fn dressed(&self, pic: Image, r: Option<Rect>) -> Image {
        let pic = match self.out {
            Some((w, h)) => pic.resized(w, h),
            None => pic,
        };
        self.look.apply(&pic, self.scale(), r.map(|r| self.tone_in(r)), self.paper.as_deref(), &self.fonts)
    }

    /// Every area as a picture of its own.
    pub fn pictures(&self) -> Vec<Image> {
        self.areas().into_iter().map(|r| self.dressed(self.flat(r), Some(r))).collect()
    }

    /// The finished picture, at full physical resolution. Several areas become one.
    pub fn render(&self) -> Image {
        if self.areas.is_empty() {
            return self.dressed(self.flat(self.sel), Some(self.sel));
        }
        let mut rs = self.areas();
        // Side by side if that is how they stand, else below each other.
        let beside = rs.iter().all(|a| rs.iter().all(|b| a.bottom().min(b.bottom()) - a.y.max(b.y) > a.h.min(b.h) / 2));
        crate::order(&mut rs, |r| if beside { crate::both(r.x, r.y) } else { crate::both(r.y, r.x) });
        let gap = (10.0 * self.scale()) as i32;
        let more = gap * (rs.len() as i32 - 1);
        let sum = |f: fn(&Rect) -> i32| rs.iter().map(f).sum::<i32>();
        let most = |f: fn(&Rect) -> i32| rs.iter().map(f).max().unwrap_or(1);
        let (w, h) = if beside { (sum(|r| r.w) + more, most(|r| r.h)) } else { (most(|r| r.w), sum(|r| r.h) + more) };
        let mut all = Image::filled(w, h, 0xFFFFFFFF);
        let mut at = pt(0, 0);
        for r in rs {
            all.blit(&self.flat(r), at.x, at.y);
            if beside { at.x += r.w + gap } else { at.y += r.h + gap }
        }
        self.dressed(all, None)
    }

    /// How much brighter than white the finished picture of `r` was on the screen. What was
    /// drawn on it is as bright as paper.
    pub fn glow(&self, r: Rect, pic: &Image) -> Option<Image> {
        if self.shots.iter().all(|s| s.glow.is_none()) || self.talk.as_ref().is_some_and(|t| t.is_both()) {
            return None;
        }
        let mut flat = self.flat_of(r, false);
        let mut all = Image::filled(r.w, r.h, 0xFF00_0000);
        for s in &self.shots {
            let (Some(glow), part) = (&s.glow, s.rect.intersect(&r)) else { continue };
            for y in part.y..part.bottom() {
                for x in part.x..part.right() {
                    let (to, from) = (pt(x - r.x, y - r.y), pt(x - s.rect.x, y - s.rect.y));
                    if flat.get(to.x, to.y) == s.img.get(from.x, from.y) {
                        all.px[(to.y * r.w + to.x) as usize] = glow.get(from.x, from.y);
                    }
                }
            }
        }
        if let Some((w, h)) = self.out {
            (flat, all) = (flat.resized(w, h), all.resized(w, h));
        }
        // What the look adds around it does not shine, and what it rounds off is gone.
        let o = self.look.outer(flat.rect(), self.scale());
        let mut out = Image::filled(pic.w, pic.h, 0xFF00_0000);
        for y in 0..flat.h {
            for x in 0..flat.w {
                let at = pt(x - o.x, y - o.y);
                if all.get(x, y) != 0xFF00_0000 && pic.get(at.x, at.y) == flat.get(x, y) {
                    out.px[(at.y * pic.w + at.x) as usize] = all.get(x, y);
                }
            }
        }
        out.px.iter().any(|p| *p != 0xFF00_0000).then_some(out)
    }

    /// The selection without any drawings, for recognition. What is covered stays covered.
    /// `old`: without a translation too.
    pub fn plain(&self, old: bool) -> Image {
        let r = self.sel;
        let mut img = Image::new(r.w, r.h);
        let mut c = Canvas::on(&mut img, pt(r.x, r.y));
        self.lay_base(&mut c, r, old);
        self.paint_covers(&mut c);
        img
    }

    fn paint_covers(&self, c: &mut Canvas) {
        let base = |p: Point| self.base_clamped(p);
        let sc = Scene { fonts: &self.fonts, base: &base, all: &self.annots };
        for a in self.annots.iter().filter(|a| matches!(a.kind, Kind::Hide { .. } | Kind::HideBrush { .. })) {
            a.paint(c, &sc);
        }
    }

    /// For the history: pictures whose drawings can be changed again, except for covers.
    pub fn keep(&self) -> Vec<Kept> {
        let one = |r: Rect| {
            let pic = self.flat_of(r, false);
            let near = |a: &&Rc<Annot>| a.bounds(Some(&self.fonts)).intersects(&r) && !matches!(a.kind, Kind::Hide { .. } | Kind::HideBrush { .. });
            let mut drawn: Vec<Rc<Annot>> = self.annots.iter().filter(near).cloned().collect();
            if drawn.is_empty() {
                return Kept { pic, marks: String::new(), under: None };
            }
            // Only the places drawn on are worth keeping twice.
            let mut under = Image::new(r.w, r.h);
            let mut c = Canvas::on(&mut under, pt(r.x, r.y));
            let spot = drawn.iter().any(|a| matches!(a.kind, Kind::Spotlight { .. }));
            for a in &drawn {
                let b = if spot { r } else { a.bounds(Some(&self.fonts)).intersect(&r) };
                c.with_clip(b, |c| {
                    self.lay_base(c, b, false);
                    self.paint_covers(c);
                });
            }
            for a in &mut drawn {
                Rc::make_mut(a).shift(-r.x as f32, -r.y as f32);
            }
            Kept { pic, marks: marks::write(&drawn), under: Some(under) }
        };
        self.areas().into_iter().map(one).collect()
    }

    /// Take a picture from the history up again: `self` shows its base, and these go on it.
    pub fn restore(&mut self, text: &str) {
        self.annots = marks::read(text);
        self.undo.clear();
        self.redo.clear();
        self.repaint_all();
        self.refresh();
    }
}
