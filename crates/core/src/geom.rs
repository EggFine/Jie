//! Integer geometry in physical pixels. Every coordinate in Jie is a physical
//! pixel of the virtual desktop; scaling only ever decides how big UI is drawn.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

pub const fn pt(x: i32, y: i32) -> Point {
    Point { x, y }
}

impl std::ops::Add for Point {
    type Output = Point;
    fn add(self, o: Point) -> Point {
        pt(self.x + o.x, self.y + o.y)
    }
}

impl std::ops::Sub for Point {
    type Output = Point;
    fn sub(self, o: Point) -> Point {
        pt(self.x - o.x, self.y - o.y)
    }
}

/// Half-open rectangle: covers `x..x + w`, `y..y + h`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub const fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub const EMPTY: Rect = rect(0, 0, 0, 0);

    /// Rectangle spanned by two corner pixels, both included.
    pub fn from_corners(a: Point, b: Point) -> Rect {
        let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
        let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
        rect(x0, y0, x1 - x0 + 1, y1 - y0 + 1)
    }

    pub const fn from_edges(l: i32, t: i32, r: i32, b: i32) -> Rect {
        rect(l, t, r - l, b - t)
    }

    pub const fn right(&self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub const fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub const fn area(&self) -> i64 {
        if self.is_empty() { 0 } else { self.w as i64 * self.h as i64 }
    }

    pub const fn center(&self) -> Point {
        pt(self.x + self.w / 2, self.y + self.h / 2)
    }

    pub const fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.y >= self.y && p.x < self.right() && p.y < self.bottom()
    }

    pub const fn contains_rect(&self, o: &Rect) -> bool {
        o.x >= self.x && o.y >= self.y && o.right() <= self.right() && o.bottom() <= self.bottom()
    }

    pub fn intersect(&self, o: &Rect) -> Rect {
        let l = self.x.max(o.x);
        let t = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        if r <= l || b <= t { Rect::EMPTY } else { Rect::from_edges(l, t, r, b) }
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        !self.intersect(o).is_empty()
    }

    /// Smallest rectangle holding both; empty ones don't count.
    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Rect::from_edges(
            self.x.min(o.x),
            self.y.min(o.y),
            self.right().max(o.right()),
            self.bottom().max(o.bottom()),
        )
    }

    pub const fn offset(&self, dx: i32, dy: i32) -> Rect {
        rect(self.x + dx, self.y + dy, self.w, self.h)
    }

    /// Grow by `d` on every side (shrink when negative).
    pub const fn grow(&self, d: i32) -> Rect {
        rect(self.x - d, self.y - d, self.w + 2 * d, self.h + 2 * d)
    }

    /// Move (never resize, unless larger than `bounds`) so that it fits.
    pub fn clamp_into(&self, bounds: &Rect) -> Rect {
        let w = self.w.min(bounds.w);
        let h = self.h.min(bounds.h);
        rect(
            self.x.clamp(bounds.x, bounds.right() - w),
            self.y.clamp(bounds.y, bounds.bottom() - h),
            w,
            h,
        )
    }

    /// `self` minus `o`, as up to four non-overlapping rectangles.
    pub fn subtract(&self, o: &Rect, out: &mut Vec<Rect>) {
        let i = self.intersect(o);
        if i.is_empty() {
            if !self.is_empty() {
                out.push(*self);
            }
            return;
        }
        for r in [
            Rect::from_edges(self.x, self.y, self.right(), i.y),
            Rect::from_edges(self.x, i.bottom(), self.right(), self.bottom()),
            Rect::from_edges(self.x, i.y, i.x, i.bottom()),
            Rect::from_edges(i.right(), i.y, self.right(), i.bottom()),
        ] {
            if !r.is_empty() {
                out.push(r);
            }
        }
    }
}

/// A short list of screen areas waiting to be repainted.
#[derive(Default, Debug, Clone)]
pub struct Damage(pub Vec<Rect>);

impl Damage {
    pub fn add(&mut self, r: Rect) {
        if r.is_empty() || self.0.iter().any(|o| o.contains_rect(&r)) {
            return;
        }
        self.0.retain(|o| !r.contains_rect(o));
        // Merging two areas is worth it when the merged box costs no more pixels.
        if let Some(i) = self.0.iter().position(|o| o.union(&r).area() <= o.area() + r.area()) {
            let merged = self.0.swap_remove(i).union(&r);
            return self.add(merged);
        }
        self.0.push(r);
        if self.0.len() > 24 {
            let all = self.0.drain(..).fold(Rect::EMPTY, |a, b| a.union(&b));
            self.0.push(all);
        }
    }

    /// Everything that differs between two versions of a filled rectangle.
    pub fn add_xor(&mut self, a: Rect, b: Rect) {
        let mut v = Vec::new();
        a.subtract(&b, &mut v);
        b.subtract(&a, &mut v);
        for r in v {
            self.add(r);
        }
    }

    /// Only the band around the outline of `r`.
    pub fn add_frame(&mut self, r: Rect, band: i32) {
        let mut v = Vec::new();
        r.grow(band).subtract(&r.grow(-band), &mut v);
        for r in v {
            self.add(r);
        }
    }

    pub fn take(&mut self) -> Vec<Rect> {
        std::mem::take(&mut self.0)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtract_covers_exactly_the_difference() {
        let a = rect(0, 0, 10, 10);
        for b in [rect(3, 3, 4, 4), rect(-5, -5, 8, 8), rect(20, 0, 5, 5), rect(0, 0, 10, 10), rect(0, 4, 10, 2)] {
            let mut v = Vec::new();
            a.subtract(&b, &mut v);
            for y in -6..12 {
                for x in -6..12 {
                    let p = pt(x, y);
                    let want = a.contains(p) && !b.contains(p);
                    assert_eq!(v.iter().filter(|r| r.contains(p)).count(), want as usize, "{b:?} at {p:?}");
                }
            }
        }
    }

    #[test]
    fn damage_never_loses_an_area() {
        let mut d = Damage::default();
        let mut all = Vec::new();
        for i in 0..60 {
            let r = rect((i * 37) % 200, (i * 53) % 150, 5 + i % 9, 3 + i % 7);
            d.add(r);
            all.push(r);
        }
        for r in all {
            for p in [pt(r.x, r.y), pt(r.right() - 1, r.bottom() - 1)] {
                assert!(d.0.iter().any(|o| o.contains(p)));
            }
        }
    }
}
