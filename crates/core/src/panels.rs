//! Small windows besides the overlay: menus, the long-screenshot panel, messages.
//! Each is a plain value that can paint itself and say what was clicked.

use crate::canvas::{Canvas, mix};
use crate::geom::{Point, Rect, pt, rect};
use crate::image::Image;
use crate::stops::{Kind, Stop, View};
use crate::text::Fonts;
use crate::ui::{ACCENT, Icon, icon, theme, tr};

fn body(c: &mut Canvas, r: Rect) {
    let t = theme();
    c.fill_rect(r, t.panel);
    c.frame(r, 1, mix(t.panel, t.text, 45));
}

// ---- menu ---------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Item<T> {
    pub icon: Icon,
    pub text: String,
    pub key: String,
    pub what: T,
    pub on: bool,
    /// Draw a line above.
    pub split: bool,
}

pub struct Menu<T> {
    pub items: Vec<Item<T>>,
    pub hover: Option<usize>,
    pub scale: f32,
}

impl<T: Clone> Menu<T> {
    pub fn new(scale: f32) -> Menu<T> {
        Menu { items: Vec::new(), hover: None, scale }
    }

    pub fn add(&mut self, icon: Icon, text: &str, key: &str, what: T) -> &mut Item<T> {
        self.items.push(Item { icon, text: text.into(), key: key.into(), what, on: false, split: false });
        self.items.last_mut().unwrap()
    }

    fn u(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    pub fn size(&self, f: &Fonts) -> (i32, i32) {
        let px = 13.5 * self.scale;
        let w = self.items.iter().map(|i| f.width(&i.text, px) + if i.key.is_empty() { 0.0 } else { f.width(&i.key, px) + 28.0 * self.scale });
        let w = w.fold(0.0f32, f32::max) as i32 + self.u(64.0);
        (w.max(self.u(170.0)), self.row(self.items.len()).y + self.u(6.0))
    }

    /// Row rectangle with width still open; also valid one past the end.
    fn row(&self, n: usize) -> Rect {
        let splits = self.items.iter().take(n + 1).filter(|i| i.split).count() as i32;
        rect(self.u(6.0), self.u(6.0) + n as i32 * self.u(32.0) + splits * self.u(9.0), 0, self.u(32.0))
    }

    pub fn at(&self, p: Point) -> Option<usize> {
        (0..self.items.len()).find(|&i| {
            let r = self.row(i);
            p.y >= r.y && p.y < r.bottom() && p.x >= 0
        })
    }

    pub fn paint(&self, c: &mut Canvas, f: &Fonts) {
        let t = theme();
        let all = c.bounds;
        body(c, all);
        let px = 13.5 * self.scale;
        for (i, it) in self.items.iter().enumerate() {
            let r = self.row(i);
            let r = rect(all.x + r.x, all.y + r.y, all.w - 2 * r.x, r.h);
            if it.split {
                c.fill_rect(rect(r.x + self.u(4.0), r.y - self.u(5.0), r.w - self.u(8.0), 1), t.line);
            }
            let hot = self.hover == Some(i);
            if hot {
                c.fill_rrect(r, 6.0 * self.scale, t.hover);
            }
            let ink = if it.on { t.accent } else { t.text };
            icon(c, it.icon, rect(r.x + self.u(4.0), r.y, self.u(30.0), r.h), self.u(18.0), ink);
            let y = r.y + (r.h - f.metrics(px).1 as i32) / 2;
            f.put(c, &it.text, (r.x + self.u(38.0)) as f32, y, px, ink);
            let kw = f.width(&it.key, px * 0.9);
            f.put(c, &it.key, r.right() as f32 - kw - 9.0 * self.scale, y + 1, px * 0.9, t.faint);
        }
    }
}

// ---- long screenshot -------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScrollCmd {
    Auto,
    /// Left to right instead of down.
    Sideways,
    Done,
    Cancel,
}

pub struct ScrollPanel {
    pub scale: f32,
    pub preview: Image,
    pub height: i32,
    pub auto: bool,
    pub sideways: bool,
    pub lost: bool,
    pub can_auto: bool,
    pub hover: Option<ScrollCmd>,
}

impl ScrollPanel {
    fn u(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    pub fn size(&self) -> (i32, i32) {
        (self.u(212.0), self.u(428.0))
    }

    pub fn preview_size(&self) -> (i32, i32) {
        (self.u(188.0), self.u(300.0))
    }

    fn buttons(&self) -> [(ScrollCmd, Rect); 4] {
        let (w, h) = self.size();
        let m = self.u(12.0);
        let y = h - m - self.u(34.0);
        [
            (ScrollCmd::Cancel, rect(m, y, self.u(40.0), self.u(34.0))),
            (ScrollCmd::Auto, rect(m + self.u(46.0), y, self.u(62.0), self.u(34.0))),
            (ScrollCmd::Done, rect(w - m - self.u(74.0), y, self.u(74.0), self.u(34.0))),
            (ScrollCmd::Sideways, rect(w - m - self.u(58.0), m + self.u(322.0), self.u(58.0), self.u(24.0))),
        ]
    }

    pub fn at(&self, p: Point) -> Option<ScrollCmd> {
        self.buttons().into_iter().find(|b| b.1.contains(p)).map(|b| b.0).filter(|b| *b != ScrollCmd::Auto || self.can_auto)
    }

    pub fn paint(&self, c: &mut Canvas, f: &Fonts) {
        let t = theme();
        let o = pt(c.bounds.x, c.bounds.y);
        let all = c.bounds;
        body(c, all);
        let s = self.scale;
        let m = self.u(12.0);
        let (pw, ph) = self.preview_size();
        let well = rect(o.x + m, o.y + m, pw, ph);
        c.fill_rrect(well, 6.0 * s, t.hover);
        let img = &self.preview;
        c.blend(img, pt(well.x + (pw - img.w) / 2, well.y + (ph - img.h).max(0)), 255);
        let (text, ink) = if self.lost {
            (tr("滚太快了，往回滚一点", "Too fast, scroll back a little").to_string(), 0xFFE5484D)
        } else if self.auto {
            (format!("{} {} px", tr("自动滚动中，", "Scrolling, "), self.height), t.accent)
        } else {
            (format!("{} {} px", tr("已截", "Captured"), self.height), t.text)
        };
        f.put(c, &text, well.x as f32, well.bottom() + self.u(8.0), 13.0 * s, ink);
        let hint =
            if self.can_auto { tr("自己滚，或点自动", "Scroll or use Auto") } else { tr("在画面里滚动即可", "Just scroll it") };
        f.put(c, hint, well.x as f32, well.bottom() + self.u(27.0), 11.5 * s, t.faint);
        for (cmd, r) in self.buttons() {
            let r = r.offset(o.x, o.y);
            let hot = self.hover == Some(cmd);
            match cmd {
                ScrollCmd::Cancel => {
                    c.fill_rrect(r, 8.0 * s, if hot { t.line } else { t.hover });
                    icon(c, Icon::Close, r, self.u(17.0), 0xFFE5484D);
                }
                ScrollCmd::Auto => {
                    if !self.can_auto {
                        continue;
                    }
                    c.fill_rrect(
                        r,
                        8.0 * s,
                        if self.auto {
                            t.soft_accent
                        } else if hot {
                            t.line
                        } else {
                            t.hover
                        },
                    );
                    let ink = if self.auto { t.accent } else { t.text };
                    f.put_centered(c, if self.auto { tr("停", "Stop") } else { tr("自动", "Auto") }, r, 13.5 * s, ink);
                }
                ScrollCmd::Sideways => {
                    c.fill_rrect(
                        r,
                        6.0 * s,
                        if self.sideways {
                            t.soft_accent
                        } else if hot {
                            t.line
                        } else {
                            t.hover
                        },
                    );
                    let ink = if self.sideways { t.accent } else { t.text };
                    f.put_centered(c, tr("横着滚", "Across"), r, 11.5 * s, ink);
                }
                ScrollCmd::Done => {
                    c.fill_rrect(r, 8.0 * s, if hot { mix(t.accent, t.text, 30) } else { t.accent });
                    f.put_centered(c, tr("完成", "Done"), r, 13.5 * s, t.on_accent);
                }
            }
        }
    }
}

// ---- the finished picture in the corner ----------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CardCmd {
    /// The picture itself: draw on it; or pull it into another program.
    Edit,
    Copy,
    Save,
    Pin,
    Share,
    Close,
}

pub struct Card {
    pub scale: f32,
    /// Already small, see [`Card::fit`].
    pub pic: Image,
    /// What has been done with it.
    pub text: String,
    pub hover: Option<CardCmd>,
    /// The pointer is on it.
    pub near: bool,
    pub can_share: bool,
}

impl Card {
    fn u(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    /// Shrink a picture to the size it has on the card.
    pub fn fit(pic: &Image, scale: f32) -> Image {
        let (w, h) = (236.0 * scale, 150.0 * scale);
        let k = (w / pic.w as f32).min(h / pic.h as f32).min(1.0);
        pic.resized(((pic.w as f32 * k) as i32).max(1), ((pic.h as f32 * k) as i32).max(1))
    }

    pub fn size(&self) -> (i32, i32) {
        (self.u(252.0), (self.pic.h + self.u(50.0)).max(self.u(92.0)))
    }

    fn buttons(&self) -> Vec<(CardCmd, Icon, Rect)> {
        let (w, h) = self.size();
        let mut all = vec![(CardCmd::Copy, Icon::Copy), (CardCmd::Save, Icon::Save), (CardCmd::Pin, Icon::Pin)];
        if self.can_share {
            all.push((CardCmd::Share, Icon::Share));
        }
        all.push((CardCmd::Edit, Icon::Pen));
        let b = self.u(32.0);
        let x = self.u(8.0);
        let y = h - self.u(37.0);
        let mut v: Vec<_> = all.into_iter().enumerate().map(|(i, a)| (a.0, a.1, rect(x + i as i32 * (b + self.u(2.0)), y, b, b))).collect();
        v.push((CardCmd::Close, Icon::Close, rect(w - b - self.u(6.0), y, b, b)));
        v
    }

    pub fn at(&self, p: Point) -> Option<CardCmd> {
        if let Some(b) = self.buttons().iter().find(|b| b.2.contains(p)) {
            return Some(b.0);
        }
        rect(0, 0, self.size().0, self.size().1 - self.u(42.0)).contains(p).then_some(CardCmd::Edit)
    }

    pub fn paint(&self, c: &mut Canvas, f: &Fonts) {
        let t = theme();
        let s = self.scale;
        let all = c.bounds;
        body(c, all);
        let room = rect(all.x, all.y + self.u(8.0), all.w, all.h - self.u(50.0));
        let at = pt(room.center().x - self.pic.w / 2, room.center().y - self.pic.h / 2);
        c.blend(&self.pic, at, 255);
        c.frame(rect(at.x, at.y, self.pic.w, self.pic.h).grow(1), 1, t.line);
        if !self.near {
            icon(c, Icon::Check, rect(all.x + self.u(6.0), all.bottom() - self.u(37.0), self.u(30.0), self.u(32.0)), self.u(18.0), t.accent);
            let y = all.bottom() - self.u(21.0) - f.metrics(13.0 * s).1 as i32 / 2;
            f.put(c, &f.fit(&self.text, (all.w - self.u(50.0)) as f32, 13.0 * s), (all.x + self.u(38.0)) as f32, y, 13.0 * s, t.text);
            return;
        }
        for (cmd, ic, r) in self.buttons() {
            let r = r.offset(all.x, all.y);
            let hot = self.hover == Some(cmd);
            if hot {
                c.fill_rrect(r, 7.0 * s, t.hover);
            }
            icon(c, ic, r, self.u(17.0), if hot { t.accent } else { t.text });
        }
    }
}

impl<T: Clone> View for Menu<T> {
    fn stops(&self, _: &Fonts) -> Vec<Stop> {
        let wide = self.u(200.0);
        let one = |(i, it): (usize, &Item<T>)| {
            Stop::new(Kind::Row, Rect { w: wide, ..self.row(i) }, &it.text).help(&it.key).on(it.on).here(self.hover == Some(i))
        };
        self.items.iter().enumerate().map(one).collect()
    }
}

impl View for ScrollPanel {
    fn stops(&self, _: &Fonts) -> Vec<Stop> {
        let (w, h) = self.size();
        let mut v =
            vec![Stop::new(Kind::Text, rect(0, 0, w, h - self.u(50.0)), tr("长截图", "Scrolling capture")).value(format!("{} px", self.height))];
        v.extend(self.buttons().into_iter().map(|(cmd, r)| match cmd {
            ScrollCmd::Cancel => Stop::new(Kind::Button, r, tr("退出", "Cancel")),
            ScrollCmd::Auto => Stop::new(Kind::Toggle, r, tr("自动", "Auto")).on(self.auto).off(!self.can_auto),
            ScrollCmd::Done => Stop::new(Kind::Button, r, tr("完成", "Done")),
            ScrollCmd::Sideways => Stop::new(Kind::Toggle, r, tr("横着滚", "Across")).on(self.sideways),
        }));
        v
    }
}

impl View for Card {
    fn stops(&self, _: &Fonts) -> Vec<Stop> {
        let (w, h) = self.size();
        let mut v = vec![Stop::new(Kind::Text, rect(0, 0, w, h - self.u(42.0)), &self.text)];
        v.extend(self.buttons().into_iter().map(|(cmd, _, r)| {
            let name = match cmd {
                CardCmd::Edit => tr("接着画", "Draw on it"),
                CardCmd::Copy => tr("复制", "Copy"),
                CardCmd::Save => tr("保存", "Save"),
                CardCmd::Pin => tr("贴在屏幕上", "Pin to the screen"),
                CardCmd::Share => tr("分享", "Share"),
                CardCmd::Close => tr("关闭", "Close"),
            };
            Stop::new(Kind::Button, r, name)
        }));
        v
    }
}

/// App mark: viewfinder corners around a solid dot.
pub fn logo(c: &mut Canvas, r: Rect) {
    let k = r.w as f32 / 32.0;
    c.fill_rrect(r, 7.5 * k, ACCENT);
    let (x, y) = (r.x as f32, r.y as f32);
    let w = 3.0 * k;
    let l = |c: &mut Canvas, a: f32, b: f32, d: f32, e: f32| c.line(x + a * k, y + b * k, x + d * k, y + e * k, w, 0xFFFFFFFF);
    for (cx, cy, dx, dy) in [(8.0, 8.0, 1.0, 1.0), (24.0, 8.0, -1.0, 1.0), (8.0, 24.0, 1.0, -1.0), (24.0, 24.0, -1.0, -1.0)] {
        l(c, cx, cy, cx + dx * 4.6, cy);
        l(c, cx, cy, cx, cy + dy * 4.6);
    }
    c.fill_rrect(rect((x + 12.0 * k) as i32, (y + 12.0 * k) as i32, (8.0 * k) as i32, (8.0 * k) as i32), 2.0 * k, 0xFFFFFFFF);
}

/// The app mark as a picture with transparent corners.
pub fn logo_image(size: i32) -> Image {
    let mut img = Image::new(size, size);
    logo(&mut Canvas::on(&mut img, pt(0, 0)), rect(0, 0, size, size));
    img
}

/// Short message in a small window of its own.
pub struct Toast {
    pub text: String,
    pub scale: f32,
    pub icon: Icon,
}

impl Toast {
    pub fn size(&self, f: &Fonts) -> (i32, i32) {
        ((f.width(&self.text, 14.0 * self.scale) + 62.0 * self.scale) as i32, (46.0 * self.scale) as i32)
    }

    pub fn paint(&self, c: &mut Canvas, f: &Fonts) {
        let t = theme();
        let r = c.bounds;
        body(c, r);
        let s = self.scale;
        icon(c, self.icon, rect(r.x + (8.0 * s) as i32, r.y, (34.0 * s) as i32, r.h), (20.0 * s) as i32, t.accent);
        let y = r.y + (r.h - f.metrics(14.0 * s).1 as i32) / 2;
        f.put(c, &self.text, r.x as f32 + 46.0 * s, y, 14.0 * s, t.text);
    }
}
