//! Where text stands in a picture and how it looks there: its colour, size and weight, the
//! ground it stands on, and how much room there is around it. Then the picture without it.

use crate::canvas::Canvas;
use crate::geom::{Rect, pt, rect};
use crate::image::Image;
use crate::text::Fonts;
use crate::words::{Page, Row};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Center,
    Right,
}

/// A text of the picture: a word on a button, a row of a list, a paragraph.
#[derive(Clone, Debug)]
pub struct Block {
    pub text: String,
    /// A row of a program.
    pub code: bool,
    /// What the letters themselves cover, row by row.
    pub rows: Vec<Rect>,
    pub ink: u32,
    pub px: f32,
    /// How much ink it has, next to ordinary letters of ours with 1.
    pub heavy: f32,
    /// Where the letters of the first row stand.
    pub base: i32,
    /// From one row to the next; 0 for a single one.
    pub pitch: f32,
    pub side: Side,
    /// Where the same text may grow to without touching anything.
    pub room: Rect,
    /// It stands on a photo, where new letters need something behind them.
    pub rough: bool,
}

impl Block {
    pub fn moved(&self, dx: i32, dy: i32) -> Block {
        let rows = self.rows.iter().map(|r| r.offset(dx, dy)).collect();
        Block { rows, base: self.base + dy, room: self.room.offset(dx, dy), ..self.clone() }
    }

    pub fn area(&self) -> Rect {
        self.rows.iter().fold(Rect::EMPTY, |a, r| a.union(r))
    }
}

type Rgb = [i32; 3];

fn split(p: u32) -> Rgb {
    [(p >> 16 & 255) as i32, (p >> 8 & 255) as i32, (p & 255) as i32]
}

fn join(c: Rgb) -> u32 {
    0xFF00_0000 | (c[0].clamp(0, 255) as u32) << 16 | (c[1].clamp(0, 255) as u32) << 8 | c[2].clamp(0, 255) as u32
}

fn far(a: Rgb, b: Rgb) -> i32 {
    (0..3).map(|i| (a[i] - b[i]).abs()).max().unwrap_or(0)
}

/// The ground around a row.
struct Ground {
    at: Rgb,
    /// Change per 1024 pixels to the right and down.
    dx: Rgb,
    dy: Rgb,
    mid: (i32, i32),
    flat: bool,
    /// On a photo there is no ground to speak of, only the colour of the letters.
    rough: Option<Rgb>,
}

impl Ground {
    fn of(img: &Image, r: Rect) -> Ground {
        let out = r.grow((r.h / 6).clamp(2, 6)).intersect(&img.rect());
        let mut all: Vec<(i32, i32, Rgb)> = Vec::new();
        let step = ((out.w * out.h / 3000).max(1) as f32).sqrt() as i32 + 1;
        for y in out.y..out.bottom() {
            let edge = !(r.y..r.bottom()).contains(&y);
            for x in (out.x..out.right()).step_by(if edge { 1 } else { step as usize }) {
                if edge || (y - out.y) % step == 0 {
                    all.push((x, y, split(img.get(x, y))));
                }
            }
        }
        // The colour that most of it has: around the row, and inside it.
        let mut bins: Vec<(u32, i32, i32)> = Vec::new();
        for (x, y, c) in &all {
            let k = ((c[0] >> 4) << 8 | (c[1] >> 4) << 4 | c[2] >> 4) as u32;
            let i = bins.iter().position(|b| b.0 == k).unwrap_or_else(|| {
                bins.push((k, 0, 0));
                bins.len() - 1
            });
            if r.contains(pt(*x, *y)) { bins[i].2 += 1 } else { bins[i].1 += 1 }
        }
        let color = |k: u32| [(k >> 8 & 15) as i32 * 16 + 8, (k >> 4 & 15) as i32 * 16 + 8, (k & 15) as i32 * 16 + 8];
        let (around, inside) = bins.iter().fold((1, 1), |n, b| (n.0 + b.1, n.1 + b.2));
        let mid = color(bins.iter().max_by_key(|b| b.1 * 2 + b.2.min(b.1 * 4)).map_or(0, |b| b.0));
        // What is common inside and rare around it: the letters.
        let own = |b: &&(u32, i32, i32)| b.2 as i64 * 1000 / inside as i64 - b.1 as i64 * 4000 / around as i64;
        let letters = color(bins.iter().max_by_key(own).map_or(0, |b| b.0));
        let mut near: Vec<(i32, i32, Rgb)> = all.iter().filter(|a| far(a.2, mid) <= 24).copied().collect();
        let share = near.len() * 100 / all.len().max(1);
        // A gradient goes on beyond those of one colour.
        for _ in 0..2 {
            let g = Ground::fit(&near, r);
            let more: Vec<(i32, i32, Rgb)> = all.iter().filter(|a| far(a.2, g.color(a.0, a.1)) <= 20).copied().collect();
            if more.len() <= near.len() {
                break;
            }
            near = more;
        }
        let mut g = Ground::fit(&near, r);
        let mut one: Vec<(u32, usize)> = Vec::new();
        for a in &near {
            let n = one.len();
            match one.iter_mut().find(|o| o.0 == join(a.2)) {
                Some(o) => o.1 += 1,
                None if n < 64 => one.push((join(a.2), 1)),
                None => {}
            }
        }
        if let Some((c, n)) = one.iter().max_by_key(|o| o.1)
            && n * 10 > near.len() * 8
        {
            g = Ground { at: split(*c), dx: [0; 3], dy: [0; 3], flat: true, ..g };
        }
        if share < 34 && near.len() * 100 / all.len().max(1) < 50 {
            g.rough = Some(letters);
        }
        g
    }

    /// A plane through the colours.
    fn fit(all: &[(i32, i32, Rgb)], r: Rect) -> Ground {
        let (mx, my) = (r.center().x, r.center().y);
        let n = all.len().max(1) as i64;
        let (mut sx, mut sy, mut sxx, mut syy) = (0i64, 0i64, 0i64, 0i64);
        let mut s = [[0i64; 3]; 3];
        for (x, y, c) in all {
            let (x, y) = ((x - mx) as i64, (y - my) as i64);
            (sx, sy, sxx, syy) = (sx + x, sy + y, sxx + x * x, syy + y * y);
            for i in 0..3 {
                s[i][0] += c[i] as i64;
                s[i][1] += c[i] as i64 * x;
                s[i][2] += c[i] as i64 * y;
            }
        }
        let (vx, vy) = ((sxx - sx * sx / n).max(1), (syy - sy * sy / n).max(1));
        let (mut at, mut dx, mut dy) = ([0; 3], [0; 3], [0; 3]);
        for i in 0..3 {
            let (kx, ky) = ((s[i][1] - s[i][0] * sx / n) * 1024 / vx, (s[i][2] - s[i][0] * sy / n) * 1024 / vy);
            (dx[i], dy[i]) = (kx as i32, ky as i32);
            at[i] = ((s[i][0] - (kx * sx + ky * sy) / 1024) / n) as i32;
        }
        Ground { at, dx, dy, mid: (mx, my), flat: false, rough: None }
    }

    fn color(&self, x: i32, y: i32) -> Rgb {
        if self.flat {
            return self.at;
        }
        let (x, y) = (x - self.mid.0, y - self.mid.1);
        std::array::from_fn(|i| self.at[i] + (self.dx[i] * x + self.dy[i] * y) / 1024)
    }
}

/// The letters of one row, as a mask over `r`.
struct Ink {
    r: Rect,
    on: Vec<bool>,
    /// What the letters cover.
    tight: Rect,
    color: u32,
    /// How much is covered, in whole pixels.
    amount: f32,
}

impl Ink {
    fn get(&self, x: i32, y: i32) -> bool {
        self.r.contains(pt(x, y)) && self.on[((y - self.r.y) * self.r.w + x - self.r.x) as usize]
    }

    fn of(img: &Image, row: Rect, g: &Ground) -> Option<Ink> {
        let more = (row.h / 3).max(2);
        let r = row.grow(more).intersect(&img.rect());
        let (w, h) = (r.w as usize, r.h as usize);
        if w == 0 || h == 0 {
            return None;
        }
        let low = if g.rough.is_some() { 96 } else { 16 };
        let far_at = |i: usize| {
            let (x, y) = (r.x + (i % w) as i32, r.y + (i / w) as i32);
            let c = split(img.get(x, y));
            g.rough.map_or_else(|| far(c, g.color(x, y)), |own| 255 - (far(c, own) * 2).min(255))
        };
        let d: Vec<u8> = (0..w * h).map(|i| far_at(i).min(255) as u8).collect();
        let mut ink: Vec<bool> = d.iter().map(|d| *d as i32 > low).collect();
        // A line below the words, or through them, belongs to the page.
        for y in 0..h {
            let (mut run, mut best) = (0, 0);
            for x in 0..w {
                run = if ink[y * w + x] { run + 1 } else { 0 };
                best = best.max(run);
            }
            if best * 10 > row.w * 7 && best > row.h * 2 {
                ink[y * w..(y + 1) * w].fill(false);
            }
        }
        // What starts inside the row belongs to it. What goes on far beyond is a frame.
        let inside = |i: usize| row.grow(1).contains(pt(r.x + (i % w) as i32, r.y + (i / w) as i32));
        let mut on = vec![false; w * h];
        let mut seen = vec![false; w * h];
        let mut todo = Vec::new();
        for s in 0..w * h {
            if !ink[s] || seen[s] || !inside(s) {
                continue;
            }
            let mut part = Vec::new();
            let mut ends = false;
            todo.push(s);
            seen[s] = true;
            while let Some(i) = todo.pop() {
                part.push(i);
                let (x, y) = (i % w, i / w);
                ends |= x == 0 && r.x > 0 || y == 0 && r.y > 0 || x == w - 1 && r.right() < img.w || y == h - 1 && r.bottom() < img.h;
                for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                    if nx < w && ny < h && ink[ny * w + nx] && !seen[ny * w + nx] {
                        seen[ny * w + nx] = true;
                        todo.push(ny * w + nx);
                    }
                }
            }
            for i in part {
                on[i] = !ends || inside(i);
            }
        }
        let mut tight = Rect::EMPTY;
        // Faint edges would make everything a little larger than it is.
        let top = d.iter().zip(&on).filter(|p| *p.1).map(|p| *p.0).max()? as i32;
        // How far each one is from the ground, channel by channel.
        let mut away: Vec<[f32; 3]> = Vec::new();
        for (i, _) in on.iter().enumerate().filter(|p| *p.1) {
            let (x, y) = (r.x + (i % w) as i32, r.y + (i / w) as i32);
            if d[i] as i32 * 5 >= top * 2 {
                tight = tight.union(&rect(x, y, 1, 1));
            }
            let (c, under) = (split(img.get(x, y)), g.color(x, y));
            away.push(std::array::from_fn(|k| (c[k] - under[k]) as f32));
        }
        // Windows gives the edges of letters a tint, red on one side and blue on the other.
        // Taken together they have the colour that was meant; how strong it is, the fullest
        // parts of pixels tell.
        let sum: [f32; 3] = std::array::from_fn(|k| away.iter().map(|a| a[k]).sum());
        let most = sum.iter().fold(1.0f32, |m, s| m.max(s.abs()));
        let way = sum.map(|s| s / most);
        let full = |a: &[f32; 3]| (0..3).filter(|k| way[*k].abs() > 0.5).map(|k| a[k] / way[k]).fold(0.0, f32::max);
        let mut fullest: Vec<f32> = away.iter().map(full).collect();
        fullest.sort_unstable_by(f32::total_cmp);
        let fullest = &fullest[fullest.len() * 9 / 10..];
        let strong = (fullest.iter().sum::<f32>() / fullest.len() as f32).max(1.0);
        let whole = way.iter().map(|w| w * w).sum::<f32>() * strong;
        let covered = |a: &[f32; 3]| ((0..3).map(|k| a[k] * way[k]).sum::<f32>() / whole).clamp(0.0, 1.0);
        let amount = match g.rough {
            Some(_) => d.iter().zip(&on).filter(|p| *p.1).map(|p| (*p.0 as f32 / top as f32).min(1.0)).sum(),
            None => away.iter().map(covered).sum(),
        };
        let under = g.color(tight.center().x, tight.center().y);
        let color = join(g.rough.unwrap_or(std::array::from_fn(|k| (under[k] as f32 + way[k] * strong).round() as i32)));
        (!tight.is_empty()).then_some(Ink { r, on, tight, color, amount })
    }
}

/// How a text comes out with our letters at one size: what they cover, from the start of the
/// line and from its base, and how much of it is ink.
fn drawn(f: &Fonts, text: &str, px: f32) -> Option<(Rect, f32)> {
    let l = f.line(text, px);
    let (w, h) = (l.width.ceil() as i32 + px as i32 * 2, px as i32 * 3);
    let mut img = Image::new(w.clamp(1, 6000), h.max(1));
    let (left, base) = (px as i32, px as i32 * 2);
    f.draw(&mut Canvas::on(&mut img, pt(0, 0)), &l, left as f32, base, px, 0xFFFF_FFFF);
    let (mut r, mut sum) = (Rect::EMPTY, 0.0);
    for y in 0..img.h {
        for (x, p) in img.row(y).iter().enumerate().filter(|p| *p.1 >> 24 > 0) {
            sum += (p >> 24) as f32 / 255.0;
            if p >> 24 > 100 {
                r = r.union(&rect(x as i32, y, 1, 1));
            }
        }
    }
    (!r.is_empty()).then(|| (r.offset(-left, -base), sum))
}

fn middle(v: &mut [f32]) -> f32 {
    v.sort_unstable_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// Look at every text of a picture, and take all of it out of a copy.
pub fn study(img: &Image, page: &Page, f: &Fonts) -> (Vec<Block>, Image) {
    let mut bare = img.clone();
    let mut blocks = Vec::new();
    let mut grounds = Vec::new();
    for (rows, code, text) in page.pieces() {
        let rows: Vec<&Row> = rows.into_iter().map(|i| &page.rows[i]).filter(|r| r.r.h > 3 && img.rect().contains_rect(&r.r)).collect();
        let Some(first) = rows.first() else { continue };
        let ground = Ground::of(img, first.r);
        let inks: Vec<Ink> = rows.iter().filter_map(|r| Ink::of(img, r.r, &ground)).collect();
        if inks.len() != rows.len() {
            continue;
        }
        let (mut sizes, mut weights, mut bases) = (Vec::new(), Vec::new(), Vec::new());
        for (r, ink) in rows.iter().zip(&inks) {
            let Some((at, _)) = drawn(f, &r.text, 64.0) else { continue };
            let (w, h) = (ink.tight.w as f32 / at.w as f32 * 64.0, (ink.tight.h as f32 + 0.7) / at.h as f32 * 64.0);
            // Letters of another font are wider or narrower, but about as high.
            let px = if (w / h - 1.0).abs() < 0.16 { w } else { h };
            sizes.push(px);
            bases.push(ink.tight.bottom() - (at.bottom() as f32 * px / 64.0).round() as i32);
            if let Some((_, much)) = drawn(f, &r.text, px.max(4.0)) {
                weights.push(ink.amount / much.max(1.0));
            }
        }
        if sizes.is_empty() {
            continue;
        }
        let pitch = if bases.len() > 1 { (bases[bases.len() - 1] - bases[0]) as f32 / (bases.len() - 1) as f32 } else { 0.0 };
        let tight: Vec<Rect> = inks.iter().map(|i| i.tight).collect();
        let longest = inks.iter().max_by_key(|i| i.tight.w).map_or(0, |i| i.color);
        inks.iter().for_each(|i| wipe(&mut bare, i, &ground));
        blocks.push(Block {
            text,
            code,
            ink: longest,
            px: middle(&mut sizes),
            heavy: middle(&mut weights),
            base: bases[0],
            pitch,
            side: side_of(&tight),
            room: Rect::EMPTY,
            rows: tight,
            rough: ground.rough.is_some(),
        });
        grounds.push(ground);
    }
    alike(&mut blocks);
    rooms(&mut blocks, &grounds, &bare);
    (blocks, bare)
}

/// Several rows tell themselves which edge they keep.
fn side_of(rows: &[Rect]) -> Side {
    if rows.len() < 2 {
        return Side::Left;
    }
    let spread = |v: &dyn Fn(&Rect) -> i32| rows.iter().map(v).max().unwrap_or(0) - rows.iter().map(v).min().unwrap_or(0);
    let h = rows[0].h.max(6);
    let (l, c, r) = (spread(&|r| r.x), spread(&|r| r.center().x), spread(&|r| r.right()));
    match () {
        _ if l <= h / 2 => Side::Left,
        _ if c <= h / 2 => Side::Center,
        _ if r <= h / 2 => Side::Right,
        _ => Side::Left,
    }
}

/// Texts of one kind get one size and one weight: what was measured differs by a hair.
fn alike(blocks: &mut [Block]) {
    let old: Vec<(f32, f32, Rgb, Rect)> = blocks.iter().map(|b| (b.px, b.heavy, split(b.ink), b.area())).collect();
    for (b, me) in blocks.iter_mut().zip(&old) {
        let close = |o: &&(f32, f32, Rgb, Rect)| (o.0 / me.0 - 1.0).abs() < 0.12;
        let kind = |o: &&(f32, f32, Rgb, Rect)| far(o.2, me.2) < 40;
        // What stands in one row is of one size, whatever its colour.
        let row = |o: &&(f32, f32, Rgb, Rect)| (o.3.center().y - me.3.center().y).abs() < me.3.h / 2 && o.3.h * 2 > me.3.h;
        let mut sizes: Vec<f32> = old.iter().filter(close).filter(|o| kind(o) || row(o)).map(|o| o.0).collect();
        // To the half: what people choose, and what stays still when something changes.
        b.px = (middle(&mut sizes) * 2.0).round() / 2.0;
        // Short words say little about their weight.
        let mut all: Vec<f32> = old.iter().filter(close).filter(|o| kind(o) && (o.1 - me.1).abs() < 0.2).map(|o| o.1).collect();
        b.heavy = middle(&mut all);
    }
}

/// How far each one may grow, and which edge the single rows keep.
fn rooms(blocks: &mut [Block], grounds: &[Ground], bare: &Image) {
    let areas: Vec<Rect> = blocks.iter().map(Block::area).collect();
    for i in 0..blocks.len() {
        let (r, g) = (areas[i], &grounds[i]);
        let h = blocks[i].rows[0].h.max(6);
        let free =
            |x: i32, y: i32| bare.rect().contains(pt(x, y)) && far(split(bare.get(x, y)), g.color(x, y)) <= if g.rough.is_some() { 60 } else { 12 };
        let others = |p: Rect| areas.iter().enumerate().any(|(j, o)| j != i && o.grow(1).intersects(&p));
        let tall = || (r.y..r.bottom()).step_by(1 + (r.h / 60) as usize);
        let most = (r.w * 3).max(h * 30);
        let walk = |from: i32, step: i32| {
            (0..most).take_while(|k| tall().all(|y| free(from + k * step, y)) && !others(rect(from + k * step, r.y, 1, r.h))).count() as i32
        };
        let (left, right) = (walk(r.x - 1, -1), walk(r.right(), 1));
        let wide = || (r.x..r.right()).step_by(1 + (r.w / 120) as usize);
        let down = (0..h * 6).take_while(|k| wide().all(|x| free(x, r.bottom() + k)) && !others(rect(r.x, r.bottom() + k, r.w, 1))).count() as i32;
        // Distance that it keeps on its own side it keeps on the other.
        let pad = left.clamp(h / 3, h);
        let b = &mut blocks[i];
        let (at_left, at_right) = (r.x - left <= 0 || left >= most, r.right() + right >= bare.w || right >= most);
        if b.rows.len() == 1 && !at_left && !at_right && left > h / 4 && g.rough.is_none() && (left - right).abs() <= (h / 3).max(3) && left < h * 14
        {
            b.side = Side::Center;
        }
        let (l, r2) = match b.side {
            Side::Left => (r.x, r.right() + (right - pad).max(0)),
            Side::Right => (r.x - (left - pad).max(0), r.right()),
            Side::Center => {
                let both = (left.min(right) - (h / 3).max(3)).max(0);
                (r.x - both, r.right() + both)
            }
        };
        b.room = Rect::from_edges(l, r.y, r2, r.bottom() + (down - h / 2).max(0));
    }
    // Rows below each other that share their middle or their right edge, but not the left.
    let sides: Vec<Side> = blocks.iter().map(|b| b.side).collect();
    for i in 0..blocks.len() {
        if blocks[i].rows.len() > 1 || sides[i] != Side::Left {
            continue;
        }
        let (r, h) = (areas[i], areas[i].h.max(6));
        let near = |o: &Rect| (o.y - r.y).abs() < h * 5 && *o != r && (o.w - r.w).abs() > 4;
        let (mut l, mut c, mut e) = (0, 0, 0);
        for o in areas.iter().filter(|o| near(o)) {
            l += ((o.x - r.x).abs() < 3) as i32;
            c += ((o.center().x - r.center().x).abs() < 3) as i32;
            e += ((o.right() - r.right()).abs() < 3) as i32;
        }
        let side = if l == 0 && c > 0 && c >= e {
            Side::Center
        } else if l == 0 && e > 0 {
            Side::Right
        } else {
            continue;
        };
        let b = &mut blocks[i];
        let more = b.room.right() - r.right();
        b.side = side;
        let left = more.min(r.x);
        b.room = if side == Side::Right {
            Rect::from_edges(r.x - left, b.room.y, r.right(), b.room.bottom())
        } else {
            Rect::from_edges(r.x - left, b.room.y, r.right() + left, b.room.bottom())
        };
    }
}

/// Put the ground where the letters were.
fn wipe(img: &mut Image, ink: &Ink, g: &Ground) {
    let more = if g.rough.is_some() { 3 } else { (ink.r.h / 24).clamp(1, 3) };
    let r = ink.r.grow(more + 1).intersect(&img.rect());
    let (w, h) = (r.w as usize, r.h as usize);
    let mut gone = vec![false; w * h];
    for (i, _) in ink.on.iter().enumerate().filter(|p| *p.1) {
        let (x, y) = (ink.r.x + i as i32 % ink.r.w, ink.r.y + i as i32 / ink.r.w);
        for (dx, dy) in (-more..=more).flat_map(|dy| (-more..=more).map(move |dx| (dx, dy))) {
            let (x, y) = (x + dx - r.x, y + dy - r.y);
            if (0..r.w).contains(&x) && (0..r.h).contains(&y) {
                gone[(y * r.w + x) as usize] = true;
            }
        }
    }
    if g.rough.is_none() {
        // Only what differs: a line right below the letters is not theirs.
        for (i, e) in gone.iter_mut().enumerate().filter(|e| *e.1) {
            let (x, y) = (r.x + (i % w) as i32, r.y + (i / w) as i32);
            let d = far(split(img.get(x, y)), g.color(x, y));
            *e = d <= 60 || ink.get(x, y) || !g.flat && d <= 90;
        }
    }
    if g.flat {
        for (i, _) in gone.iter().enumerate().filter(|e| *e.1) {
            img.px[((r.y + (i / w) as i32) * img.w + r.x + (i % w) as i32) as usize] = join(g.at);
        }
        return;
    }
    // From the nearest pixel that stays, in each of four directions.
    let mut sum = vec![[0f32; 4]; w * h];
    let px: Vec<Rgb> = (0..w * h).map(|i| split(img.get(r.x + (i % w) as i32, r.y + (i / w) as i32))).collect();
    let mut go = |line: &mut dyn Iterator<Item = usize>| {
        let mut last: Option<(Rgb, f32)> = None;
        for i in line {
            if !gone[i] {
                last = Some((px[i], 0.0));
            } else if let Some((c, d)) = &mut last {
                *d += 1.0;
                let k = 1.0 / (*d * *d);
                (0..3).for_each(|n| sum[i][n] += c[n] as f32 * k);
                sum[i][3] += k;
            }
        }
    };
    for y in 0..h {
        go(&mut (y * w..(y + 1) * w));
        go(&mut (y * w..(y + 1) * w).rev());
    }
    for x in 0..w {
        go(&mut (x..w * h).step_by(w));
        go(&mut (x..w * h).step_by(w).collect::<Vec<_>>().into_iter().rev());
    }
    for i in (0..w * h).filter(|i| gone[*i]) {
        let (x, y) = (r.x + (i % w) as i32, r.y + (i / w) as i32);
        let c = if sum[i][3] > 0.0 { std::array::from_fn(|n| (sum[i][n] / sum[i][3]).round() as i32) } else { g.color(x, y) };
        img.px[(y * img.w + x) as usize] = join(c);
    }
}
