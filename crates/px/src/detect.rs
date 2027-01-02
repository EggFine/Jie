//! Snapping without asking the system: finds buttons, rows, panels and cards
//! from the pixels alone. Works the same on every desktop, inside videos,
//! remote sessions and games, and needs no accessibility permission.

use crate::geom::{Point, Rect};
use crate::image::Image;

/// Straight edges of a screenshot, as runs along each pixel boundary.
pub struct Edges {
    w: i32,
    h: i32,
    /// `rows[y]`: runs `(x0, x1)` where row `y - 1` differs from row `y`.
    rows: Vec<Vec<(i32, i32)>>,
    /// `cols[x]`: runs `(y0, y1)` where column `x - 1` differs from column `x`.
    cols: Vec<Vec<(i32, i32)>>,
    /// Interface scale: how large a rounded corner may be.
    scale: f32,
}

const MIN_RUN: i32 = 14;
const MAX_GAP: i32 = 2;

#[inline(always)]
fn differs(a: u32, b: u32) -> bool {
    let d = |s: u32| (((a >> s) & 255) as i32 - ((b >> s) & 255) as i32).abs();
    d(0) > 4 || d(8) > 4 || d(16) > 4
}

/// Collects set positions into runs, forgiving tiny gaps but not dotted text.
struct Runs<'a> {
    out: &'a mut Vec<(i32, i32)>,
    start: i32,
    last: i32,
    count: i32,
}

impl Runs<'_> {
    fn hit(&mut self, x: i32) {
        if x - self.last > MAX_GAP + 1 {
            self.flush();
            self.start = x;
            self.count = 0;
        }
        self.last = x;
        self.count += 1;
    }

    fn flush(&mut self) {
        let len = self.last + 1 - self.start;
        if len >= MIN_RUN && self.count * 20 >= len * 18 {
            self.out.push((self.start, self.last + 1));
        }
    }
}

impl Edges {
    pub fn find(img: &Image, scale: f32) -> Edges {
        let (w, h) = (img.w, img.h);
        let mut rows = vec![Vec::new(); h as usize + 1];
        for y in 1..h {
            let (a, b) = (img.row(y - 1), img.row(y));
            if a == b {
                continue;
            }
            let mut r = Runs { out: &mut rows[y as usize], start: -100, last: -100, count: 0 };
            for x in 0..w as usize {
                if differs(a[x], b[x]) {
                    r.hit(x as i32);
                }
            }
            r.flush();
        }
        // Columns: walk in row order for the cache, one open run per column.
        let mut cols: Vec<Vec<(i32, i32)>> = vec![Vec::new(); w as usize + 1];
        let mut open = vec![(-100i32, -100i32, 0i32); w as usize + 1];
        for y in 0..h {
            let row = img.row(y);
            for x in 1..w as usize {
                if differs(row[x - 1], row[x]) {
                    let (s, l, c) = open[x];
                    let mut r = Runs { out: &mut cols[x], start: s, last: l, count: c };
                    r.hit(y);
                    open[x] = (r.start, r.last, r.count);
                }
            }
        }
        for (x, &(start, last, count)) in open.iter().enumerate() {
            Runs { out: &mut cols[x], start, last, count }.flush();
        }
        // The picture's own border counts as an edge all the way round.
        rows[0] = vec![(0, w)];
        rows[h as usize] = vec![(0, w)];
        cols[0] = vec![(0, h)];
        cols[w as usize] = vec![(0, h)];
        Edges { w, h, rows, cols, scale }
    }

    /// Boxes around `p`, smallest first, each holding the one before.
    pub fn boxes_at(&self, p: Point) -> Vec<Rect> {
        if p.x < 0 || p.y < 0 || p.x >= self.w || p.y >= self.h {
            return Vec::new();
        }
        let through = |lines: &[Vec<(i32, i32)>], at: i32, pos: i32| -> Option<(i32, i32, i32)> {
            lines[at as usize].iter().find(|r| r.0 <= pos && pos < r.1).map(|r| (at, r.0, r.1))
        };
        const N: usize = 48;
        let tops: Vec<_> = (0..=p.y).rev().filter_map(|y| through(&self.rows, y, p.x)).take(N).collect();
        let bottoms: Vec<_> = (p.y + 1..=self.h).filter_map(|y| through(&self.rows, y, p.x)).take(N).collect();
        let lefts: Vec<_> = (0..=p.x).rev().filter_map(|x| through(&self.cols, x, p.y)).take(N).collect();
        let rights: Vec<_> = (p.x + 1..=self.w).filter_map(|x| through(&self.cols, x, p.y)).take(N).collect();

        let mut found = Vec::new();
        for &(t, tx0, tx1) in &tops {
            for &(b, bx0, bx1) in &bottoms {
                let round = ((b - t) / 3).min((14.0 * self.scale) as i32);
                let (from, to) = (tx0.max(bx0) - round, tx1.min(bx1) + round);
                // Sides must run along the whole height, rounded corners aside.
                let side = |&&(x, y0, y1): &&(i32, i32, i32)| y0 <= t + round && y1 >= b - round && x >= from && x <= to;
                let bx = match (lefts.iter().find(side), rights.iter().find(side)) {
                    (Some(l), Some(r)) => Rect::from_edges(l.0, t, r.0, b),
                    // Table rows often have lines above and below but no sides:
                    // two lines of the same length are evidence enough.
                    _ if (tx0 - bx0).abs() <= 2 && (tx1 - bx1).abs() <= 2 && (tx1 - tx0) as f32 >= 150.0 * self.scale => {
                        Rect::from_edges(tx0.min(bx0), t, tx1.max(bx1), b)
                    }
                    _ => continue,
                };
                let min = (10.0 * self.scale) as i32;
                if bx.w >= min && bx.h >= min {
                    found.push(bx);
                }
            }
        }
        crate::order(&mut found, |r| r.area());
        found.dedup();
        let mut out: Vec<Rect> = Vec::new();
        for r in found {
            match out.last() {
                Some(prev) if !r.contains_rect(prev) => continue,
                // A border has an inner and an outer edge: keep the outer.
                Some(prev) if nearly(prev, &r, (3.0 * self.scale) as i32) => *out.last_mut().unwrap() = r,
                _ => out.push(r),
            }
        }
        out
    }
}

pub fn nearly(a: &Rect, b: &Rect, by: i32) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.right() - b.right()).abs() <= by && (a.bottom() - b.bottom()).abs() <= by
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;
    use crate::geom::{pt, rect};

    fn window() -> Image {
        let mut img = Image::filled(800, 600, 0xFF2E3440);
        let mut c = Canvas::on(&mut img, pt(0, 0));
        c.fill_rect(rect(100, 80, 500, 400), 0xFFFFFFFF); // window
        c.fill_rect(rect(100, 80, 500, 40), 0xFFEDEDED); // title bar
        c.fill_rect(rect(100, 120, 150, 360), 0xFFF6F6F6); // side bar
        for i in 1..6 {
            c.fill_rect(rect(250, 120 + i * 60, 350, 1), 0xFFE0E0E0); // list lines
        }
        c.fill_rrect(rect(480, 430, 90, 32), 8.0, 0xFF1A73E8); // button
        img
    }

    #[test]
    fn nested_boxes_from_button_to_screen() {
        let e = Edges::find(&window(), 1.0);
        let b = e.boxes_at(pt(520, 445));
        assert_eq!(b[0], rect(480, 430, 90, 32), "{b:?}");
        assert!(b.contains(&rect(100, 80, 500, 400)), "window: {b:?}");
        assert_eq!(*b.last().unwrap(), rect(0, 0, 800, 600));
        for p in b.windows(2) {
            assert!(p[1].contains_rect(&p[0]));
        }
    }

    #[test]
    fn list_row_between_separators() {
        let e = Edges::find(&window(), 1.0);
        let b = e.boxes_at(pt(300, 210));
        assert!(nearly(&b[0], &rect(250, 181, 350, 59), 1), "{b:?}");
        let side = e.boxes_at(pt(150, 300));
        assert_eq!(side[0], rect(100, 120, 150, 360), "{side:?}");
    }

    #[test]
    fn table_row_without_sides() {
        let mut img = window();
        let mut c = Canvas::on(&mut img, pt(0, 0));
        c.fill_rect(rect(250, 121, 349, 358), 0xFFFFFFFF);
        for i in 0..6 {
            c.fill_rect(rect(270, 140 + i * 40, 300, 1), 0xFFE0E0E0);
        }
        let b = Edges::find(&img, 1.0).boxes_at(pt(300, 200));
        assert!(nearly(&b[0], &rect(270, 181, 300, 39), 1), "{b:?}");
    }

    #[test]
    fn plain_picture_gives_only_itself() {
        let e = Edges::find(&Image::filled(300, 200, 0xFF808080), 1.0);
        assert_eq!(e.boxes_at(pt(10, 10)), vec![rect(0, 0, 300, 200)]);
        assert!(e.boxes_at(pt(-1, 0)).is_empty());
    }
}
