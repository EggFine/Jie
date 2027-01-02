//! Put a translation where the text was: as large as it was, as long as it fits; then a
//! little smaller, and only then cut short.

use super::place::{Block, Side};
use crate::canvas::{Canvas, with_alpha};
use crate::geom::{Rect, pt, rect};
use crate::image::{Image, luma};
use crate::script::{begins, joined, runs_right};
use crate::text::{Fonts, Glyph, Line, dilate};

/// A translation, set in rows.
pub struct Set {
    lines: Vec<(Line, f32)>,
    px: f32,
    pitch: f32,
    /// Where the rows line up: paragraphs that run from right to left begin at the right.
    side: Side,
    /// Not all of it had room.
    pub cut: bool,
}

fn wide(c: char) -> bool {
    c as u32 >= 0x2E80
}

/// May not begin a row.
fn tails(c: char) -> bool {
    "，。！？；：、）》」』】〕”’…—～,.!?;:)]}%ー々ぁぃぅぇぉっゃゅょァィゥェォッャュョ".contains(c)
}

/// May not end one.
fn heads(c: char) -> bool {
    "（《「『【〔“‘([{$¥￥".contains(c)
}

/// Pieces that stay together: words with their space, single Chinese letters with the marks
/// that hang on to them.
fn bits(t: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut from = 0;
    let chars: Vec<(usize, char)> = t.char_indices().collect();
    for (i, w) in chars.windows(2).enumerate() {
        let ((_, a), (at, b)) = (w[0], w[1]);
        let word = |c: char| !wide(c) && !c.is_whitespace();
        // A dash or a slash inside a long word is a place to break.
        let inner = matches!(a, '-' | '/' | '_' | '\\') && word(b) && i > 2;
        // Thai has no spaces, but some of its syllables show where they begin.
        let thai = begins(b) && joined(a).is_some();
        let split = (a.is_whitespace() && !b.is_whitespace() || wide(a) || wide(b) || inner || thai) && !tails(b) && !heads(a) && !b.is_whitespace();
        if split {
            out.push(&t[from..at]);
            from = at;
        }
    }
    if from < t.len() {
        out.push(&t[from..]);
    }
    out
}

/// A row with a little air between Chinese and the letters of the west.
fn airy(f: &Fonts, t: &str, px: f32) -> Line {
    let mut l = f.line(t, px);
    let (mut more, mut last) = (0.0, None);
    for g in &mut l.glyphs {
        let c = t[g.at..].chars().next().unwrap_or(' ');
        let meet = |a: char, b: char| wide(a) && a.is_alphanumeric() && b.is_ascii_alphanumeric();
        if last.is_some_and(|a| meet(a, c) || meet(c, a)) {
            more += px / 6.0;
        }
        g.x += more;
        last = Some(c);
    }
    l.width += more;
    l
}

fn rows(f: &Fonts, t: &str, px: f32, w: f32) -> Vec<(String, f32)> {
    let mut out: Vec<(String, f32)> = Vec::new();
    for part in t.split('\n') {
        let mut row = String::new();
        for b in bits(part.trim()) {
            let long = format!("{row}{b}");
            if row.is_empty() || airy(f, long.trim_end(), px).width <= w {
                row = long;
                continue;
            }
            out.push((std::mem::take(&mut row), 0.0));
            row = b.into();
        }
        // A word wider than the row goes over the edge and is broken by force.
        while airy(f, row.trim_end(), px).width > w && row.chars().count() > 1 {
            let l = airy(f, &row, px);
            let mut x = 0.0;
            let over = |g: &&Glyph| {
                x += g.advance;
                g.at > 0 && x > w
            };
            let at = l.glyphs.iter().find(over).map_or(row.len(), |g| g.at);
            if at >= row.len() {
                break;
            }
            let rest = row.split_off(at);
            out.push((std::mem::replace(&mut row, rest), 0.0));
        }
        out.push((row, 0.0));
    }
    for r in &mut out {
        r.0 = r.0.trim().to_string();
        r.1 = airy(f, &r.0, px).width;
    }
    out
}

/// Find the size and the rows for a text in the place of `b`. Nothing where so little of it
/// has room that the original says more.
pub fn set(f: &Fonts, b: &Block, t: &str) -> Option<Set> {
    let area = b.area();
    let one = b.rows.len() == 1;
    let east = t.chars().any(wide);
    let least = (b.px * 0.8).max(10.0).min(b.px);
    let h = b.rows[0].h as f32;
    let mut px = b.px;
    loop {
        let natural = if one { (px * 1.35).max(h * 1.2) } else { b.pitch };
        let pitch = (if east && !one { natural.max(px * 1.3) } else { natural }).max(px * 1.12);
        // Paragraphs keep their width; a row on its own may use the room beside it.
        let w = if one { b.room.w } else { area.w.max((area.w + b.px as i32 / 2).min(b.room.w)) } as f32 + 1.0;
        let high = (b.room.bottom() - area.y) as f32;
        let most = (((high - h).max(0.0) / pitch) as usize + 1).max(b.rows.len());
        let all = rows(f, t, px, w);
        // A button gets a second row only when nothing else helps.
        let fits = all.len() <= if one && px > least + 0.1 && b.side == Side::Center { 1 } else { most } && all.iter().all(|r| r.1 <= w);
        let last = px <= least + 0.1;
        if fits || last {
            let cut = all.len() > most || all.iter().any(|r| r.1 > w);
            let mut all: Vec<(String, f32)> = all.into_iter().take(most).collect();
            if cut && let Some(r) = all.last_mut() {
                while !r.0.is_empty() && airy(f, &format!("{}…", r.0), px).width > w {
                    r.0.pop();
                }
                r.0.push('…');
            }
            let shown: usize = all.iter().map(|r| r.0.chars().count()).sum();
            if cut && shown * 2 < t.chars().count() {
                return None;
            }
            let lines = all.iter().map(|r| airy(f, &r.0, px)).map(|l| (l.width, l)).map(|(w, l)| (l, w)).collect();
            let side = if b.side == Side::Left && all.len() > 1 && runs_right(t) { Side::Right } else { b.side };
            return Some(Set { lines, px, pitch, side, cut });
        }
        px = (px - 0.5).max(least);
    }
}

impl Set {
    /// What it covers once it is drawn.
    pub fn area(&self, b: &Block) -> Rect {
        let old = b.area();
        let w = self.lines.iter().fold(0.0f32, |a, l| a.max(l.1)).ceil() as i32;
        let x = match self.side {
            Side::Left => old.x,
            Side::Center => old.center().x - w / 2,
            Side::Right => old.right() - w,
        };
        let top = b.base - (self.px * 0.95) as i32;
        rect(x, top, w, ((self.lines.len() - 1) as f32 * self.pitch + self.px * 1.25) as i32)
    }

    pub fn draw(&self, f: &Fonts, b: &Block, c: &mut Canvas) {
        let old = b.area();
        let n = self.lines.len() as f32;
        // One row stays where the old one was. More rows than before share its middle.
        let up = if b.rows.len() == 1 && self.lines.len() > 1 && b.side == Side::Center { (n - 1.0) * self.pitch / 2.0 } else { 0.0 };
        for (i, (l, w)) in self.lines.iter().enumerate() {
            let x = match self.side {
                Side::Left => old.x as f32,
                Side::Center => old.center().x as f32 - w / 2.0,
                Side::Right => old.right() as f32 - w,
            };
            // Ink begins a little after the line does.
            let y = (b.base as f32 - up + i as f32 * self.pitch).round() as i32;
            if b.rough {
                let m = f.block_mask(std::slice::from_ref(l), x, y - f.metrics(self.px).0 as i32, self.px);
                let back = if luma(b.ink) > 128 { 0xFF00_0000 } else { 0xFFFF_FFFF };
                c.mask(&dilate(&m, (self.px / 9.0).max(1.5)), 0, 0, with_alpha(back, 120));
            }
            // Thicker letters without a second font, as thick as the old ones were.
            let d = (self.px * 0.3 * (b.heavy - 1.14).max(0.0)).min(self.px * 0.05);
            if d > 0.2 {
                f.draw(c, l, x - d / 2.0, y, self.px, b.ink);
                f.draw(c, l, x + d / 2.0, y, self.px, b.ink);
            } else {
                f.draw(c, l, x, y, self.px, b.ink);
            }
        }
    }
}

/// Take what the rows of `b` cover from another picture of the same size.
fn from(out: &mut Image, other: &Image, b: &Block, more: impl Fn(i32) -> i32) {
    for r in &b.rows {
        let r = r.grow(more(r.h)).intersect(&out.rect());
        for y in r.y..r.bottom() {
            let (a, e) = ((y * out.w + r.x) as usize, (y * out.w + r.right()) as usize);
            out.px[a..e].copy_from_slice(&other.px[a..e]);
        }
    }
}

/// Put one more translation on a picture that has some already. Gives back what changed.
pub fn put(f: &Fonts, out: &mut Image, bare: &Image, b: &Block, s: &Set) -> Rect {
    from(out, bare, b, |h| (h / 3).max(3));
    s.draw(f, b, &mut Canvas::on(out, pt(0, 0)));
    let old = b.area();
    s.area(b).union(&old.grow((old.h / 3).clamp(3, 24))).grow(4)
}

/// The picture with every translation in its place. Blocks without one show the original.
pub fn paint(f: &Fonts, img: &Image, bare: &Image, blocks: &[Block], sets: &[Option<Set>]) -> Image {
    let mut out = img.clone();
    // First all of the ground, then all of the letters: neighbours stand close.
    for (b, _) in blocks.iter().zip(sets).filter(|s| s.1.is_some()) {
        from(&mut out, bare, b, |h| (h / 3).max(3));
    }
    // Neighbours without a translation lost their edges to that.
    for (b, _) in blocks.iter().zip(sets).filter(|s| s.1.is_none()) {
        from(&mut out, img, b, |_| 1);
    }
    let mut c = Canvas::on(&mut out, pt(0, 0));
    for (b, s) in blocks.iter().zip(sets) {
        if let Some(s) = s {
            s.draw(f, b, &mut c);
        }
    }
    out
}
