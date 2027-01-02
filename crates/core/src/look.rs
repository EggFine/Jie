//! How a finished picture is dressed: round corners, a shadow, room around it
//! and something to lie on. Off unless asked for; then the picture stays as it is.

use crate::canvas::{Canvas, Color, Path, mix, with_alpha};
use crate::geom::{Point, Rect, pt, rect};
use crate::image::Image;
use crate::text::Fonts;
use crate::ui::{contrast, tr};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Dress {
    /// Exactly as captured.
    #[default]
    Plain,
    /// Round corners and a shadow, nothing behind them.
    Clear,
    /// The same on a backdrop.
    Back,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Ground {
    /// A blend that goes with the picture's own colours.
    #[default]
    Auto,
    Blend(u8),
    Color(Color),
    /// The desktop's own background.
    Wallpaper,
    /// A file of the user's.
    Picture,
}

/// Name and ends of the ready-made blends.
pub const BLENDS: [(&str, &str, Color, Color); 6] = [
    ("朝霞", "Dawn", 0xFFFFD3A5, 0xFFFD6585),
    ("浅海", "Shallows", 0xFF9BE7D8, 0xFF2F80C3),
    ("夜色", "Night", 0xFF3A4A8C, 0xFF8E54C9),
    ("晨雾", "Mist", 0xFFF1F4F8, 0xFFC3CFE2),
    ("山石", "Slate", 0xFF5B6470, 0xFF23272E),
    ("新叶", "Leaf", 0xFFD9F2A4, 0xFF4CAF7A),
];

/// Width to height; the first leaves the shape to the picture.
pub const RATIOS: [(i32, i32); 7] = [(0, 0), (1, 1), (4, 3), (3, 2), (16, 9), (4, 5), (9, 16)];

#[derive(Clone, PartialEq, Debug)]
pub struct Look {
    pub dress: Dress,
    /// In units of the interface scale, like `pad`.
    pub radius: u8,
    /// Strength of the shadow in percent.
    pub shadow: u8,
    pub pad: u8,
    pub ground: Ground,
    pub ratio: u8,
    pub caption: String,
    /// File for [`Ground::Picture`].
    pub picture: String,
}

impl Default for Look {
    fn default() -> Look {
        Look { dress: Dress::Plain, radius: 12, shadow: 50, pad: 40, ground: Ground::Auto, ratio: 0, caption: String::new(), picture: String::new() }
    }
}

/// A picture to lie on, and the same at the size last asked for.
pub struct Paper {
    img: Image,
    fitted: RefCell<Option<Rc<Image>>>,
}

impl Paper {
    /// Kept no larger than a big screen.
    pub fn new(img: Image) -> Paper {
        let k = 3840.0 / img.w.max(img.h).max(1) as f32;
        let mut img = if k < 1.0 { img.resized((img.w as f32 * k) as i32, (img.h as f32 * k) as i32) } else { img };
        // See-through parts become white.
        for p in &mut img.px {
            *p = crate::canvas::over(0xFFFFFFFF, *p);
        }
        Paper { img, fitted: RefCell::default() }
    }

    /// Scaled to cover `w` by `h`, the middle kept.
    fn cover(&self, w: i32, h: i32) -> Rc<Image> {
        if let Some(f) = self.fitted.borrow().as_ref().filter(|f| f.w == w && f.h == h) {
            return f.clone();
        }
        let i = &self.img;
        let k = (w as f32 / i.w as f32).max(h as f32 / i.h as f32);
        let (cw, ch) = (((w as f32 / k).round() as i32).clamp(1, i.w), ((h as f32 / k).round() as i32).clamp(1, i.h));
        let f = Rc::new(i.crop(rect((i.w - cw) / 2, (i.h - ch) / 2, cw, ch)).resized(w, h));
        *self.fitted.borrow_mut() = Some(f.clone());
        f
    }
}

impl Look {
    pub fn is_plain(&self) -> bool {
        self.dress == Dress::Plain
    }

    /// The whole picture including what is added around `pic`.
    pub fn outer(&self, pic: Rect, s: f32) -> Rect {
        let p = self.pad as f32 * s;
        match self.dress {
            Dress::Plain => pic,
            // The shadow falls down: less room above, more below.
            Dress::Clear => {
                let (t, b) = ((p * 0.7) as i32, (p * 1.3) as i32);
                Rect::from_edges(pic.x - p as i32, pic.y - t, pic.right() + p as i32, pic.bottom() + b)
            }
            Dress::Back => {
                let p = p as i32;
                let below = if self.caption.is_empty() { p } else { p.max((44.0 * s) as i32) };
                let r = Rect::from_edges(pic.x - p, pic.y - p, pic.right() + p, pic.bottom() + below);
                let (rw, rh) = RATIOS[self.ratio as usize % RATIOS.len()];
                if rw == 0 {
                    return r;
                }
                // Only ever larger, never cutting the picture.
                let w = r.w.max((r.h as f32 * rw as f32 / rh as f32).round() as i32);
                let h = r.h.max((w as f32 * rh as f32 / rw as f32).round() as i32);
                if w > 30_000 || h > 30_000 {
                    return r;
                }
                rect(r.x - (w - r.w) / 2, r.y - (h - r.h) / 2, w, h)
            }
        }
    }

    /// Lay everything around `pic`, whose pixels are on the canvas already. `bare`
    /// restores what would be seen without any backdrop.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(&self, c: &mut Canvas, pic: Rect, s: f32, tone: Color, paper: Option<&Paper>, bare: &dyn Fn(&mut Canvas, Rect), f: &Fonts) {
        let all = self.outer(pic, s);
        if self.is_plain() || !c.sees(all) {
            return;
        }
        // Small pictures would turn into pills.
        let rad = (self.radius as f32 * s).min(pic.w.min(pic.h) as f32 * 0.16);
        let n = rad.ceil() as i32;
        let squares = [
            rect(pic.x, pic.y, n, n),
            rect(pic.right() - n, pic.y, n, n),
            rect(pic.x, pic.bottom() - n, n, n),
            rect(pic.right() - n, pic.bottom() - n, n, n),
        ];
        // The corners are lifted off, the backdrop laid, then rounded back on.
        let kept: Vec<Image> = squares.iter().map(|k| lift(c, *k)).collect();
        let mut area = Vec::new();
        all.subtract(&pic, &mut area);
        area.extend(squares);
        let p = self.pad as f32 * s;
        let blur = if self.dress == Dress::Clear { p * 0.9 } else { (26.0 * s).min(p.max(8.0 * s)) };
        for a in area {
            c.with_clip(a, |c| {
                if self.dress == Dress::Back {
                    self.paint_ground(c, all, tone, paper);
                } else {
                    bare(c, a);
                }
                if self.shadow > 0 && blur >= 1.0 {
                    c.shadow(pic, rad, blur, (blur * 0.32) as i32, self.shadow as u32 * 255 / 100);
                }
            });
        }
        let mut path = Path::new();
        path.rrect(pic.x as f32, pic.y as f32, pic.right() as f32, pic.bottom() as f32, rad, false);
        for (k, img) in squares.iter().zip(&kept) {
            path.fill(k.intersect(&c.clip), &mut |y, x0, x1, cov| {
                let row = &img.row(y - k.y)[(x0 - k.x) as usize..(x1 - k.x) as usize];
                c.blend_row(row, pt(x0, y), cov);
            });
        }
        if self.dress == Dress::Back && !self.caption.is_empty() {
            self.paint_caption(c, pic, all, s, tone, paper, f);
        }
    }

    fn ground_at(&self, p: Point, all: Rect, ends: (Color, Color)) -> Color {
        if let Ground::Color(c) = self.ground {
            return c;
        }
        let t = ((p.x - all.x) as i64 * 255 / all.w.max(1) as i64 + (p.y - all.y) as i64 * 255 / all.h.max(1) as i64) / 2;
        mix(ends.0, ends.1, t.clamp(0, 255) as u32)
    }

    fn ends(&self, tone: Color) -> (Color, Color) {
        match self.ground {
            Ground::Blend(n) => {
                let b = BLENDS[n as usize % BLENDS.len()];
                (b.2, b.3)
            }
            _ => ends_of(tone),
        }
    }

    /// The paper, if this look lies on one.
    fn on_paper<'a>(&self, paper: Option<&'a Paper>) -> Option<&'a Paper> {
        paper.filter(|_| matches!(self.ground, Ground::Wallpaper | Ground::Picture))
    }

    fn paint_ground(&self, c: &mut Canvas, all: Rect, tone: Color, paper: Option<&Paper>) {
        if let Some(p) = self.on_paper(paper) {
            return c.blit(&p.cover(all.w, all.h), pt(all.x, all.y));
        }
        let (v, ends) = (c.clip, self.ends(tone));
        for y in v.y..v.bottom() {
            for x in (v.x..v.right()).step_by(2) {
                c.clear(rect(x, y, 2, 1), self.ground_at(pt(x, y), all, ends));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_caption(&self, c: &mut Canvas, pic: Rect, all: Rect, s: f32, tone: Color, paper: Option<&Paper>, f: &Fonts) {
        let room = rect(all.x + (12.0 * s) as i32, pic.bottom(), all.w - (24.0 * s) as i32, all.bottom() - pic.bottom());
        let mut px = (13.0 * s).min(room.h as f32 * 0.4);
        let w = f.width(&self.caption, px);
        if w > room.w as f32 {
            px *= room.w as f32 / w;
        }
        // Ink that reads on whatever is there.
        let m = room.center();
        let under = match self.on_paper(paper) {
            Some(p) => p.cover(all.w, all.h).get(m.x - all.x, m.y - all.y),
            None => self.ground_at(m, all, self.ends(tone)),
        };
        f.put_centered(c, &self.caption, room, px, with_alpha(contrast(under), 200));
    }

    /// Dress a finished picture. Without a tone its own is taken.
    pub fn apply(&self, pic: &Image, s: f32, tone: Option<Color>, paper: Option<&Paper>, f: &Fonts) -> Image {
        if self.is_plain() {
            return pic.clone();
        }
        let all = self.outer(pic.rect(), s);
        let mut img = Image::new(all.w, all.h);
        let mut c = Canvas::on(&mut img, pt(all.x, all.y));
        c.blit(pic, pt(0, 0));
        let tone = tone.unwrap_or_else(|| tone_of(pic.rect(), &|p| pic.get(p.x, p.y)));
        self.paint(&mut c, pic.rect(), s, tone, paper, &|c, r| c.clear(r, 0), f);
        img
    }

    pub fn to_line(&self) -> String {
        let ground = match self.ground {
            Ground::Auto => "auto".into(),
            Ground::Blend(n) => format!("blend{n}"),
            Ground::Color(c) => format!("{:06x}", c & 0xFFFFFF),
            Ground::Wallpaper => "wallpaper".into(),
            Ground::Picture => "picture".into(),
        };
        let dress = ["plain", "clear", "back"][self.dress as usize];
        let text = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        format!("{dress} {} {} {} {ground} {}\t{}\t{}", self.radius, self.shadow, self.pad, self.ratio, text(&self.caption), text(&self.picture))
    }

    pub fn from_line(s: &str) -> Option<Look> {
        let mut it = s.split('\t');
        let v: Vec<&str> = it.next()?.split_whitespace().collect();
        let [dress, radius, shadow, pad, ground, ratio] = v[..] else { return None };
        let n = |s: &str, max: u8| s.parse::<u8>().unwrap_or(0).min(max);
        Some(Look {
            dress: match dress {
                "clear" => Dress::Clear,
                "back" => Dress::Back,
                _ => Dress::Plain,
            },
            radius: n(radius, 60),
            shadow: n(shadow, 100),
            pad: n(pad, 200),
            ground: match ground {
                "wallpaper" => Ground::Wallpaper,
                "picture" => Ground::Picture,
                g if g.starts_with("blend") => Ground::Blend(n(&g[5..], BLENDS.len() as u8 - 1)),
                g => u32::from_str_radix(g, 16).map_or(Ground::Auto, |c| Ground::Color(c | 0xFF000000)),
            },
            ratio: n(ratio, RATIOS.len() as u8 - 1),
            caption: it.next().unwrap_or("").trim().into(),
            picture: it.next().unwrap_or("").trim().into(),
        })
    }

    pub fn ratio_name(&self) -> String {
        match RATIOS[self.ratio as usize % RATIOS.len()] {
            (0, _) => tr("跟图片走", "As the picture").into(),
            (w, h) => format!("{w}:{h}"),
        }
    }
}

/// The colour a picture is mostly about; grey if it is about none.
pub fn tone_of(r: Rect, at: &dyn Fn(Point) -> u32) -> Color {
    // Twelve parts of the colour wheel: how much there is, and its sum.
    let (mut wheel, mut all) = ([[0u64; 4]; 12], 0u64);
    let step = (r.w.max(r.h) / 90).max(1) as usize;
    for y in (r.y..r.bottom()).step_by(step) {
        for x in (r.x..r.right()).step_by(step) {
            let p = at(pt(x, y));
            let v = [16, 8, 0].map(|s| (p >> s) & 255);
            let d = v[0].max(v[1]).max(v[2]) - v[0].min(v[1]).min(v[2]);
            all += 255;
            if d >= 20 {
                let part = &mut wheel[hsl(p).0 as usize / 30 % 12];
                for (s, v) in part.iter_mut().zip([1, v[0], v[1], v[2]]) {
                    *s += (v * d) as u64;
                }
            }
        }
    }
    // A mark or an icon says nothing about the whole, nor do the coloured edges of letters.
    if wheel.iter().map(|w| w[0]).sum::<u64>() * 40 < all {
        return 0xFF808080;
    }
    let near = |i: usize| [wheel[(i + 11) % 12], wheel[i], wheel[(i + 1) % 12]];
    let best = (0..12).max_by_key(|i| near(*i).iter().map(|w| w[0]).sum::<u64>() + wheel[*i][0]).unwrap_or(0);
    let sum = near(best).iter().fold([0u64; 4], |a, w| [a[0] + w[0], a[1] + w[1], a[2] + w[2], a[3] + w[3]]);
    let v = |i: usize| (sum[i] / sum[0].max(1)) as u32;
    0xFF000000 | v(1) << 16 | v(2) << 8 | v(3)
}

/// Both ends of the blend that goes with a tone: equally light and colourful for every hue.
pub fn ends_of(tone: Color) -> (Color, Color) {
    let (_, c, h) = oklch(tone);
    let h = if c < 0.02 { 258.0 } else { h };
    (from_oklch(0.84, 0.07, h - 14.0), from_oklch(0.66, 0.115, h + 10.0))
}

pub fn hsl(c: Color) -> (u32, u32, u32) {
    let (r, g, b) = (((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((hi + lo) / 2.0, hi - lo);
    if d < 1e-6 {
        return (0, 0, (l * 100.0).round() as u32);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if hi == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if hi == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    ((h * 60.0).round() as u32 % 360, (s * 100.0).round() as u32, (l * 100.0).round() as u32)
}

/// Lightness, chroma and hue as eyes see them, the way CSS writes it.
pub fn oklch(c: Color) -> (f32, f32, f32) {
    let lin = |s: u32| {
        let v = ((c >> s) & 255) as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let (r, g, b) = (lin(16), lin(8), lin(0));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let q = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    let chroma = a.hypot(q);
    let hue = if chroma < 5e-4 { 0.0 } else { q.atan2(a).to_degrees().rem_euclid(360.0) };
    (0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, chroma, hue)
}

pub fn from_oklch(l: f32, c: f32, h: f32) -> Color {
    let (b, a) = h.to_radians().sin_cos();
    let (a, b) = (a * c, b * c);
    let (x, y, z) = (
        (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3),
        (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3),
        (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3),
    );
    let q = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        let v = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0).round() as u32
    };
    let r = q(4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z);
    let g = q(-1.268_438 * x + 2.609_757_4 * y - 0.341_319_38 * z);
    0xFF000000 | r << 16 | g << 8 | q(-0.004_196_086_3 * x - 0.703_418_6 * y + 1.707_614_7 * z)
}

/// Pixels currently on the canvas.
fn lift(c: &Canvas, r: Rect) -> Image {
    let mut img = Image::new(r.w, r.h);
    for y in 0..r.h {
        for (x, p) in img.row_mut(y).iter_mut().enumerate() {
            *p = c.get(pt(r.x + x as i32, r.y + y));
        }
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_survives_the_config_file() {
        let l = Look {
            dress: Dress::Back,
            ground: Ground::Color(0xFF102030),
            ratio: 4,
            caption: "截图 by me".into(),
            picture: "/home/me/a b.png".into(),
            ..Look::default()
        };
        assert_eq!(Look::from_line(&l.to_line()), Some(l));
        for g in [Ground::Auto, Ground::Blend(3), Ground::Wallpaper, Ground::Picture] {
            let l = Look { ground: g, ..Look::default() };
            assert_eq!(Look::from_line(&l.to_line()).unwrap().ground, g);
        }
        assert_eq!(Look::from_line("what"), None);
    }

    #[test]
    fn the_picture_itself_is_never_touched() {
        let f = Fonts::new([]);
        let mut pic = Image::filled(200, 120, 0xFF336699);
        pic.px[60 * 200 + 100] = 0xFF010203;
        for dress in [Dress::Plain, Dress::Clear, Dress::Back] {
            for ratio in 0..RATIOS.len() as u8 {
                let l = Look { dress, ratio, ..Look::default() };
                let o = l.outer(pic.rect(), 1.0);
                let out = l.apply(&pic, 1.0, None, None, &f);
                assert_eq!((out.w, out.h), (o.w, o.h));
                for (x, y) in [(100, 60), (20, 20), (199, 60), (100, 0)] {
                    assert_eq!(out.get(x - o.x, y - o.y), pic.get(x, y), "{dress:?} {ratio} {x},{y}");
                }
                let corner = out.get(-o.x, -o.y);
                match dress {
                    Dress::Plain => assert_eq!(corner, 0xFF336699),
                    Dress::Clear => assert!(corner >> 24 < 255),
                    Dress::Back => assert!(corner >> 24 == 255 && corner != 0xFF336699),
                }
                if dress == Dress::Back && ratio > 0 {
                    let (w, h) = RATIOS[ratio as usize];
                    assert!((out.w * h - out.h * w).abs() <= w.max(h), "{}x{}", out.w, out.h);
                }
            }
        }
    }

    #[test]
    fn oklch_matches_css() {
        let (l, c, h) = oklch(0xFFFF0000);
        assert!((l - 0.628).abs() < 0.001 && (c - 0.2577).abs() < 0.001 && (h - 29.23).abs() < 0.1, "{l} {c} {h}");
        assert!((oklch(0xFFFFFFFF).0 - 1.0).abs() < 0.001);
    }
}
