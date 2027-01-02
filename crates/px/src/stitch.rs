//! Long screenshots: joins frames of a scrolling area into one picture.
//!
//! Each frame is reduced to a small grid of brightness and detail values. The
//! shift between two frames is the one where most informative cells agree, so
//! a blinking caret, a moving scroll bar or an ad doesn't break the join.
//! Title bars and bottom bars that stay put are recognised and kept once.

use crate::image::{Image, luma};

const TILES: usize = 32;

/// Per row: `TILES` mean brightness values, then `TILES` detail values.
struct Sketch {
    h: usize,
    v: Vec<[u8; TILES * 2]>,
}

impl Sketch {
    fn of(img: &Image) -> Sketch {
        let w = img.w as usize;
        let mut v = Vec::with_capacity(img.h as usize);
        let bounds: Vec<(usize, usize)> = (0..TILES).map(|k| (k * w / TILES, ((k + 1) * w / TILES).max(k * w / TILES + 1).min(w))).collect();
        let mut line = vec![0i32; w];
        for y in 0..img.h {
            for (l, &p) in line.iter_mut().zip(img.row(y)) {
                *l = luma(p) as i32;
            }
            let mut r = [0u8; TILES * 2];
            for (k, &(a, b)) in bounds.iter().enumerate() {
                let cell = &line[a.min(w - 1)..b];
                let n = cell.len() as i32;
                r[k] = (cell.iter().sum::<i32>() / n) as u8;
                let detail: i32 = cell.windows(2).map(|p| (p[1] - p[0]).abs()).sum();
                r[TILES + k] = (detail * 4 / n).min(255) as u8;
            }
            v.push(r);
        }
        // Blend each row with its neighbours: while a page glides, text is drawn
        // between pixels and every frame has slightly different greys.
        let h = v.len();
        let soft = (0..h)
            .map(|y| {
                let (a, b, c) = (&v[y.saturating_sub(1)], &v[y], &v[(y + 1).min(h - 1)]);
                std::array::from_fn(|i| ((a[i] as u16 + 2 * b[i] as u16 + c[i] as u16) / 4) as u8)
            })
            .collect();
        Sketch { h, v: soft }
    }

    /// Cells of row `y` with something in them; blank paper fits anywhere.
    fn busy(&self, y: usize) -> u32 {
        (0..TILES).fold(0, |m, k| {
            let step = y > 0 && self.v[y][k].abs_diff(self.v[y - 1][k]) > 3;
            m | ((self.v[y][TILES + k] > 2 || step) as u32) << k
        })
    }
}

/// Which cells of two rows look alike.
fn alike(a: &[u8; TILES * 2], b: &[u8; TILES * 2]) -> u32 {
    (0..TILES).fold(0, |m, k| {
        let ok = a[k].abs_diff(b[k]) <= 6 && a[TILES + k].abs_diff(b[TILES + k]) <= 14;
        m | (ok as u32) << k
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing moved.
    Still,
    /// The page is still gliding; waiting for it to settle.
    Gliding,
    /// Moved by this many pixels (positive: further down the page).
    Moved(i32),
    /// No overlap with the last good frame: scrolled too far in one go.
    Lost,
}

pub struct Stitcher {
    out: Vec<u32>,
    w: i32,
    h: i32,
    last: Sketch,
    last_frame: Image,
    /// Page position of the last frame and the range already covered.
    pos: i32,
    top: i32,
    bottom: i32,
    /// Typical shift, to settle ties on pages made of identical rows.
    usual: i32,
    /// Newest frame of a gliding page and its shift, not joined yet.
    held: Option<(Image, i32)>,
}

impl Stitcher {
    pub fn new(first: &Image) -> Stitcher {
        Stitcher {
            out: first.px.clone(),
            w: first.w,
            h: first.h,
            last: Sketch::of(first),
            last_frame: first.clone(),
            pos: 0,
            top: 0,
            bottom: 0,
            usual: 0,
            held: None,
        }
    }

    pub fn height(&self) -> i32 {
        (self.out.len() / self.w.max(1) as usize) as i32
    }

    pub fn image(&self) -> Image {
        Image { w: self.w, h: self.height(), px: self.out.clone() }
    }

    pub fn finish(mut self) -> Image {
        // Stopped in mid-glide: the last frame still counts.
        if let Some((f, _)) = self.held.take() {
            let now = Sketch::of(&f);
            if let Some((d, head, foot)) = self.compare(&now) {
                self.join(&f, now, d, head as i32, foot as i32);
            }
        }
        Image { w: self.w, h: (self.out.len() / self.w.max(1) as usize) as i32, px: self.out }
    }

    /// Rows `from..to` of the result so far, scaled to width `w`, for the preview.
    pub fn preview(&self, w: i32, max_h: i32) -> Image {
        let h = self.height();
        let want = (h as i64 * w as i64 / self.w as i64).max(1) as i32;
        if want <= max_h {
            return self.image().resized(w, want);
        }
        // Too tall: show the newest end.
        let rows = (max_h as i64 * self.w as i64 / w as i64) as i32;
        let from = if self.pos <= self.top && self.top < 0 { 0 } else { h - rows };
        let a = from as usize * self.w as usize;
        let part = Image { w: self.w, h: rows, px: self.out[a..a + rows as usize * self.w as usize].to_vec() };
        part.resized(w, max_h)
    }

    /// Look at the next frame. Frames are only joined once the page rests, or
    /// when waiting any longer would lose the overlap.
    pub fn push(&mut self, frame: &Image) -> Step {
        if (frame.w, frame.h) != (self.w, self.h) {
            return Step::Lost;
        }
        let now = Sketch::of(frame);
        let Some((d, head, foot)) = self.compare(&now) else {
            self.held = None;
            return Step::Lost;
        };
        if d == 0 {
            self.held = None;
            return Step::Still;
        }
        let rests = self.held.as_ref().is_some_and(|h| h.1 == d);
        let far = d.unsigned_abs() as usize * 100 > (now.h - head - foot) * 40;
        if !rests && !far {
            self.held = Some((frame.clone(), d));
            return Step::Gliding;
        }
        self.held = None;
        self.join(frame, now, d, head as i32, foot as i32);
        Step::Moved(d)
    }

    /// Shift against the last joined frame, and how many rows at the top and at
    /// the bottom stay put while the rest moves.
    fn compare(&self, now: &Sketch) -> Option<(i32, usize, usize)> {
        let h = now.h;
        let (mut differ, mut busy) = ([0u32; TILES], 0u32);
        let mut moved = vec![false; h];
        for (y, m) in moved.iter_mut().enumerate() {
            let b = now.busy(y) | self.last.busy(y);
            let bad = b & !alike(&now.v[y], &self.last.v[y]);
            busy += b.count_ones();
            for (k, d) in differ.iter_mut().enumerate() {
                *d += bad >> k & 1;
            }
            // A single odd cell (a clock, a caret) doesn't make a bar move.
            *m = bad.count_ones() * 8 > b.count_ones() || bad.count_ones() > 2;
        }
        let bad: u32 = differ.iter().sum();
        if bad * 50 <= busy || !moved.contains(&true) {
            return Some((0, 0, 0));
        }
        let head = moved.iter().take_while(|m| !**m).count();
        let foot = moved.iter().rev().take_while(|m| !**m).count();
        // Columns that stand still beside the moving ones are side bars.
        let live = (0..TILES).fold(0u32, |m, k| m | ((differ[k] as usize * 50 > h) as u32) << k);
        let d = self.shift(now, head, h - foot, if live.count_ones() >= 3 { live } else { !0 })?;
        Some((d, head, foot))
    }

    fn join(&mut self, frame: &Image, now: Sketch, d: i32, head: i32, foot: i32) {
        // The sketch is blurred: find the bars' true edges on the pixels.
        let fixed = |y: i32| {
            let differ = frame.row(y).iter().zip(self.last_frame.row(y)).filter(|(a, b)| luma(**a).abs_diff(luma(**b)) > 12);
            differ.count() <= frame.w as usize / 200
        };
        let (mut head, mut foot) = (head, foot);
        while foot > 0 && !fixed(self.h - foot) {
            foot -= 1;
        }
        while foot + head < self.h && foot > 0 && fixed(self.h - foot - 1) {
            foot += 1;
        }
        while head > 0 && !fixed(head - 1) {
            head -= 1;
        }
        while foot + head < self.h && head > 0 && fixed(head) {
            head += 1;
        }
        self.last = now;
        self.last_frame = frame.clone();
        self.pos += d;
        self.usual = d;
        let w = self.w as usize;
        if self.pos > self.bottom {
            let n = self.pos - self.bottom;
            self.bottom = self.pos;
            // Join in the middle of what both show, as far as can be from bars and floating
            // buttons at either end, even ones not recognised.
            let low = (self.h - foot - n).max(0);
            let from = (low + head.min(low)) / 2;
            self.out.truncate(self.out.len() - (self.h - n - from) as usize * w);
            self.out.extend_from_slice(&frame.px[from as usize * w..]);
        } else if self.pos < self.top {
            let n = self.top - self.pos;
            self.top = self.pos;
            let high = (head + n).min(self.h);
            let upto = (high + (self.h - foot).max(high)) / 2;
            self.out.splice(..(upto - n) as usize * w, frame.px[..upto as usize * w].iter().copied());
        }
    }

    /// Best vertical shift between the last frame and `now`, if any convinces.
    fn shift(&self, now: &Sketch, from: usize, to: usize, live: u32) -> Option<i32> {
        let body = to - from;
        let ba: Vec<u32> = (0..now.h).map(|y| self.last.busy(y) & live).collect();
        let bb: Vec<u32> = (0..now.h).map(|y| now.busy(y) & live).collect();
        let min_overlap = (body / 8).max(8);
        let score = |d: i32, stride: usize| -> (u32, u32) {
            // Row y of the new frame shows what row y + d of the old one did.
            let a = (from as i32).max(from as i32 - d);
            let b = (to as i32).min(to as i32 - d);
            let (mut good, mut all) = (0u32, 0u32);
            let mut y = a as usize;
            while y < b.max(a) as usize {
                let o = (y as i32 + d) as usize;
                let m = ba[o] | bb[y];
                if m != 0 {
                    all += m.count_ones();
                    good += (m & alike(&now.v[y], &self.last.v[o])).count_ones();
                }
                y += stride;
            }
            (good, all)
        };
        let reach = (body - min_overlap.min(body)) as i32;
        let mut best: Option<(f32, i32)> = None;
        for d in -reach..=reach {
            // Reject most shifts on a sample of rows.
            let (g, n) = score(d, 4);
            if g * 2 < n {
                continue;
            }
            let (g, n) = score(d, 1);
            if n < 12 {
                continue;
            }
            // Trust grows with the number of cells compared.
            let s = g as f32 / (n as f32 + 6.0);
            let closer = |o: i32| (d - self.usual).abs() < (o - self.usual).abs();
            match best {
                Some((bs, bd)) if s < bs - 0.01 || (s < bs + 0.01 && !closer(bd)) => {}
                _ => best = Some((s, d)),
            }
        }
        best.filter(|b| b.0 > 0.6).map(|b| b.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;
    use crate::geom::{pt, rect};

    /// A page that comes to rest: the same view twice.
    fn rest(s: &mut Stitcher, f: &Image) -> Step {
        match s.push(f) {
            Step::Gliding => s.push(f),
            step => step,
        }
    }

    /// A tall page with text-like noise; `seed` varies it.
    fn page(w: i32, h: i32, seed: u32) -> Image {
        let mut img = Image::filled(w, h, 0xFFFFFFFF);
        let mut s = seed;
        let mut rnd = move || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s
        };
        let mut c = Canvas::on(&mut img, pt(0, 0));
        let mut y = 10;
        while y < h - 20 {
            let mut x = 12;
            let end = w / 2 + (rnd() % (w as u32 / 2)) as i32;
            while x < end - 20 {
                let n = 3 + (rnd() % 9) as i32;
                c.fill_rect(rect(x, y + (rnd() % 3) as i32, n, 8), 0xFF202020 + (rnd() % 64) * 0x010101);
                x += n + 2 + (rnd() % 5) as i32;
            }
            y += 16 + if rnd() % 6 == 0 { 24 } else { 0 };
        }
        img
    }

    fn view(page: &Image, y: i32, h: i32, head: i32, foot: i32) -> Image {
        let mut f = page.crop(rect(0, y, page.w, h));
        let mut c = Canvas::on(&mut f, pt(0, 0));
        c.fill_rect(rect(0, 0, page.w, head), 0xFF336699);
        c.fill_rect(rect(20, 5, 90, head - 12), 0xFFFFFFFF);
        c.fill_rect(rect(0, h - foot, page.w, foot), 0xFF993366);
        c.fill_rect(rect(50, h - foot + 5, 40, foot - 12), 0xFFFFFFFF);
        f
    }

    #[test]
    fn plain_scroll_rebuilds_the_page() {
        let p = page(640, 3000, 7);
        let mut s = Stitcher::new(&p.crop(rect(0, 0, 640, 500)));
        let mut y = 0;
        for d in [120, 37, 1, 300, 0, 400, 250, 90, 333, 410, 219, 340] {
            y += d;
            let step = rest(&mut s, &p.crop(rect(0, y, 640, 500)));
            assert_eq!(step, if d == 0 { Step::Still } else { Step::Moved(d) });
        }
        let out = s.finish();
        assert_eq!(out.h, 3000);
        assert!(out.px == p.px);
    }

    #[test]
    fn fixed_bars_appear_once() {
        let p = page(700, 2600, 11);
        let (head, foot, h) = (48, 40, 620);
        let mut s = Stitcher::new(&view(&p, 0, h, head, foot));
        let mut y = 0;
        while y < 2600 - h {
            y = (y + 210).min(2600 - h);
            assert!(matches!(rest(&mut s, &view(&p, y, h, head, foot)), Step::Moved(_)));
        }
        let out = s.finish();
        let want = view(&p, 0, 2600, head, foot);
        assert_eq!(out.h, want.h);
        assert!(out.px == want.px);
    }

    #[test]
    fn floating_button_and_wide_scroll_bar_do_not_repeat() {
        let p = page(600, 2400, 11);
        let (blue, pink) = (0xFF0044FF, 0xFFFF00AA);
        let shot = |y: i32| {
            let mut f = view(&p, y, 400, 30, 24);
            let mut c = Canvas::on(&mut f, pt(0, 0));
            c.fill_rect(rect(540, 330, 36, 36), blue);
            // A bar whose look changes over its whole height as it is used.
            c.fill_rect(rect(588, 0, 12, 400), if y == 0 { 0xFFFFFFFF } else { 0xFFD0D0D0 - (y as u32 / 90 % 2) * 0x303030 });
            c.fill_rect(rect(0, 399, 2, 1), pink);
            f
        };
        let mut s = Stitcher::new(&shot(0));
        for y in (90..=2000).step_by(90) {
            assert_eq!(rest(&mut s, &shot(y)), Step::Moved(90));
        }
        let all = s.finish();
        assert_eq!(all.h, 400 + 1980);
        assert_eq!(all.px.iter().filter(|p| **p == blue).count(), 36 * 36);
        assert_eq!(all.px.iter().filter(|p| **p == pink).count(), 2);
    }

    #[test]
    fn going_back_up_and_down_adds_nothing_twice() {
        let p = page(500, 2000, 23);
        let at = |y| p.crop(rect(0, y, 500, 400));
        let mut s = Stitcher::new(&at(600));
        for y in [700, 850, 700, 500, 300, 100, 0, 200, 450, 700, 950, 1100] {
            assert!(matches!(rest(&mut s, &at(y)), Step::Moved(_)), "at {y}");
        }
        let out = s.finish();
        assert!(out.px == p.crop(rect(0, 0, 500, 1500)).px);
    }

    #[test]
    fn jump_too_far_is_reported_not_glued() {
        let p = page(500, 4000, 5);
        let mut s = Stitcher::new(&p.crop(rect(0, 0, 500, 400)));
        assert_eq!(rest(&mut s, &p.crop(rect(0, 2000, 500, 400))), Step::Lost);
        assert_eq!(s.height(), 400);
        // Scrolling back to known ground recovers.
        assert_eq!(rest(&mut s, &p.crop(rect(0, 200, 500, 400))), Step::Moved(200));
    }

    #[test]
    fn moving_spot_and_scroll_bar_do_not_matter() {
        let p = page(640, 2400, 31);
        let frame = |y: i32, n: i32| {
            let mut f = p.crop(rect(0, y, 640, 500));
            let mut c = Canvas::on(&mut f, pt(0, 0));
            c.fill_rect(rect(630, y * 500 / 2400, 8, 100), 0xFF888888);
            c.fill_rect(rect(400 + n * 7 % 90, 200, 60, 60), 0xFF00FF00 - n as u32 * 999);
            f
        };
        let mut s = Stitcher::new(&frame(0, 0));
        for i in 1..=10 {
            assert_eq!(rest(&mut s, &frame(i * 190, i)), Step::Moved(190), "step {i}");
        }
        assert_eq!(s.height(), 2400);
    }

    #[test]
    fn side_bar_that_stays_is_ignored() {
        let p = page(640, 2400, 41);
        let bar = page(200, 500, 43);
        let frame = |y: i32| {
            let mut f = p.crop(rect(0, y, 640, 500));
            f.blit(&bar, 0, 0);
            f
        };
        let mut s = Stitcher::new(&frame(0));
        for i in 1..=8 {
            assert_eq!(rest(&mut s, &frame(i * 230)), Step::Moved(230), "step {i}");
        }
    }

    #[test]
    fn gliding_frames_are_waited_out() {
        let p = page(640, 2400, 53);
        let at = |y: i32| p.crop(rect(0, y, 640, 500));
        let mut s = Stitcher::new(&at(0));
        for y in [9, 31, 70, 110, 128] {
            assert_eq!(s.push(&at(y)), Step::Gliding);
            assert_eq!(s.height(), 500);
        }
        assert_eq!(s.push(&at(128)), Step::Moved(128));
        // A long fast scroll without any rest is joined on the way.
        let mut joined = 0;
        for y in (160..1800).step_by(60) {
            joined += matches!(s.push(&at(y)), Step::Moved(_)) as u32;
        }
        assert!(joined > 5, "{joined}");
        assert!(s.finish().px == p.crop(rect(0, 0, 640, 1780 + 500)).px);
    }

    #[test]
    fn rerendered_glyphs_still_match() {
        // Fractional scrolling redraws text with slightly different greys.
        let p = page(640, 2400, 47);
        let frame = |y: i32, k: u32| {
            let mut f = p.crop(rect(0, y, 640, 500));
            for (i, px) in f.px.iter_mut().enumerate() {
                let n = (i as u32).wrapping_mul(2654435761) >> 30 & k;
                *px = *px & 0xFF000000 | ((*px & 0x00FCFCFC) + n * 0x010101);
            }
            f
        };
        let mut s = Stitcher::new(&frame(0, 3));
        for i in 1..=8 {
            assert_eq!(rest(&mut s, &frame(i * 170, i as u32 & 3)), Step::Moved(170), "step {i}");
        }
    }
}
