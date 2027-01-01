//! Small windows besides the overlay: menus, the long-screenshot panel, settings.
//! Each is a plain value that can paint itself and say what was clicked.

use crate::canvas::{Canvas, Color, mix};
use crate::config::{Choice, Config, Hotkey, JOBS, Job};
use crate::geom::{Point, Rect, pt, rect};
use crate::image::Image;
use crate::input::{Cursor, Key, Mods};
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
    scale: f32,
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
    Done,
    Cancel,
}

pub struct ScrollPanel {
    pub scale: f32,
    pub preview: Image,
    pub height: i32,
    pub auto: bool,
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

    fn buttons(&self) -> [(ScrollCmd, Rect); 3] {
        let (w, h) = self.size();
        let m = self.u(12.0);
        let y = h - m - self.u(34.0);
        [
            (ScrollCmd::Cancel, rect(m, y, self.u(40.0), self.u(34.0))),
            (ScrollCmd::Auto, rect(m + self.u(46.0), y, self.u(62.0), self.u(34.0))),
            (ScrollCmd::Done, rect(w - m - self.u(74.0), y, self.u(74.0), self.u(34.0))),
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
        let hint = if self.can_auto {
            tr("自己滚，或点“自动”", "Scroll, or press Auto")
        } else {
            tr("在画面里滚动即可", "Just scroll the page")
        };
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
                ScrollCmd::Done => {
                    c.fill_rrect(r, 8.0 * s, if hot { mix(t.accent, t.text, 30) } else { t.accent });
                    f.put_centered(c, tr("完成", "Done"), r, 13.5 * s, t.on_accent);
                }
            }
        }
    }
}

// ---- settings ------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Set {
    Close,
    Key(usize),
    ClearKey(usize),
    Folder,
    Jpeg(bool),
    Copies,
    Autostart,
    Language(Choice),
    Theme(Choice),
}

pub struct Settings {
    pub scale: f32,
    pub config: Config,
    pub folder: String,
    /// Shortcut being recorded.
    pub listening: Option<usize>,
    pub hover: Option<Set>,
    /// Shortcuts another program already holds.
    pub taken: [bool; 5],
    /// Only the desktop may listen to keys here.
    pub by_desktop: bool,
    pub note: String,
}

const ROW: f32 = 44.0;
const TOP: f32 = 58.0;
const WIDE: f32 = 540.0;

impl Settings {
    fn u(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    pub fn size(&self) -> (i32, i32) {
        (self.u(WIDE), self.u(TOP + 11.0 * ROW + 62.0))
    }

    pub fn title_bar(&self) -> Rect {
        rect(0, 0, self.u(WIDE - 50.0), self.u(TOP - 8.0))
    }

    fn row(&self, i: usize) -> Rect {
        // A little air between shortcuts, saving and appearance.
        let gap = if i >= 9 {
            24.0
        } else if i >= 5 {
            12.0
        } else {
            0.0
        };
        rect(self.u(26.0), self.u(TOP + i as f32 * ROW + gap), self.u(WIDE - 52.0), self.u(ROW))
    }

    fn controls(&self, f: &Fonts) -> Vec<(Set, Rect, String, bool)> {
        let mut v = vec![(Set::Close, rect(self.u(WIDE - 46.0), self.u(12.0), self.u(34.0), self.u(34.0)), String::new(), false)];
        let right = self.u(WIDE - 26.0);
        let h = self.u(30.0);
        let y = |r: Rect| r.y + (r.h - h) / 2;
        for i in 0..5 {
            let r = self.row(i);
            let text = match (&self.config.keys[i], self.listening == Some(i)) {
                (_, true) => tr("按下快捷键…", "Press keys…").to_string(),
                (Some(k), _) => k.show(),
                (None, _) => tr("未设置", "None").to_string(),
            };
            v.push((Set::Key(i), rect(right - self.u(168.0), y(r), self.u(168.0), h), text, self.listening == Some(i)));
            if self.config.keys[i].is_some() && self.listening != Some(i) {
                v.push((Set::ClearKey(i), rect(right - self.u(200.0), y(r), self.u(28.0), h), String::new(), false));
            }
        }
        v.push((Set::Folder, rect(right - self.u(80.0), y(self.row(5)), self.u(80.0), h), tr("更改", "Change").into(), false));
        let mut pick = |row: usize, opts: &[(Set, &str, bool)]| {
            let ws: Vec<i32> = opts.iter().map(|o| f.width(o.1, 13.5 * self.scale) as i32 + self.u(24.0)).collect();
            let mut x = right - ws.iter().sum::<i32>();
            for (o, w) in opts.iter().zip(ws) {
                v.push((o.0, rect(x, y(self.row(row)), w, h), o.1.into(), o.2));
                x += w;
            }
        };
        let c = &self.config;
        pick(6, &[(Set::Jpeg(false), "PNG", !c.jpeg), (Set::Jpeg(true), "JPG", c.jpeg)]);
        let three = |make: fn(Choice) -> Set, now: Choice, a: &'static str, b: &'static str| {
            [
                (make(Choice::Auto), tr("跟随系统", "System"), now == Choice::Auto),
                (make(Choice::A), a, now == Choice::A),
                (make(Choice::B), b, now == Choice::B),
            ]
        };
        pick(9, &three(Set::Language, c.language, "中文", "English"));
        pick(10, &three(Set::Theme, c.theme, tr("浅色", "Light"), tr("深色", "Dark")));
        for (row, set, on) in [(7, Set::Copies, c.save_copies), (8, Set::Autostart, c.autostart)] {
            let r = self.row(row);
            v.push((set, rect(right - self.u(42.0), r.y + (r.h - self.u(24.0)) / 2, self.u(42.0), self.u(24.0)), String::new(), on));
        }
        v
    }

    pub fn at(&self, p: Point, f: &Fonts) -> Option<Set> {
        // The small clear button lies beside the field, so order doesn't matter.
        self.controls(f).into_iter().find(|c| c.1.contains(p)).map(|c| c.0)
    }

    pub fn cursor(&self) -> Cursor {
        if self.hover.is_some() { Cursor::Hand } else { Cursor::Arrow }
    }

    /// Feed a key press while recording; true once a shortcut was taken.
    pub fn record(&mut self, k: Key, m: Mods, meta: bool) -> bool {
        let Some(i) = self.listening else {
            return false;
        };
        match k {
            Key::Esc => self.listening = None,
            Key::Char(_) | Key::F(_) | Key::Print | Key::Space => {
                let h = Hotkey { mods: m, meta, key: k };
                if !h.is_safe() {
                    self.note = tr("加上 Ctrl 或 Alt，不然打字时会误触", "Add Ctrl or Alt, or typing would trigger it").into();
                    return false;
                }
                for (j, o) in self.config.keys.iter_mut().enumerate() {
                    if j != i && *o == Some(h) {
                        *o = None;
                    }
                }
                self.config.keys[i] = Some(h);
                self.listening = None;
                self.note.clear();
                return true;
            }
            _ => {}
        }
        false
    }

    pub fn paint(&self, c: &mut Canvas, f: &Fonts) {
        let t = theme();
        let s = self.scale;
        let o = pt(c.bounds.x, c.bounds.y);
        let all = c.bounds;
        body(c, all);
        logo(c, rect(o.x + self.u(24.0), o.y + self.u(17.0), self.u(26.0), self.u(26.0)));
        f.put(c, tr("截  设置", "Jie settings"), (o.x + self.u(60.0)) as f32, o.y + self.u(19.0), 16.0 * s, t.text);
        let px = 14.0 * s;
        let label = |c: &mut Canvas, i: usize, text: &str, sub: &str| {
            let r = self.row(i).offset(o.x, o.y);
            let lh = f.metrics(px).1 as i32;
            let y = if sub.is_empty() { r.y + (r.h - lh) / 2 } else { r.y + r.h / 2 - lh + self.u(3.0) };
            f.put(c, text, r.x as f32, y, px, t.text);
            f.put(c, sub, r.x as f32, y + lh - self.u(2.0), 11.5 * s, t.faint);
        };
        for (i, j) in JOBS.iter().enumerate() {
            let text = match j {
                Job::Shot => tr("截图", "Screenshot"),
                Job::PinClipboard => tr("把剪贴板贴在屏幕上", "Pin the clipboard"),
                Job::Scroll => tr("长截图", "Scrolling capture"),
                Job::Ocr => tr("识别文字", "Read text"),
                Job::Screen => tr("直接截整个屏幕", "Whole screen at once"),
            };
            let sub = match (self.taken[i], self.by_desktop) {
                (false, _) => String::new(),
                (true, false) => tr("这个快捷键被别的软件占了，换一个", "Taken by another program, choose another").into(),
                (true, true) => format!("{} jie {}", tr("要在桌面的快捷键设置里绑定命令", "Bind this command in your desktop's settings:"), j.word()),
            };
            label(c, i, text, &sub);
        }
        label(c, 5, tr("保存到", "Save to"), &self.folder);
        label(
            c,
            6,
            tr("图片格式", "Format"),
            if self.config.jpeg {
                tr("更小，略有损失", "Smaller, slightly lossy")
            } else {
                tr("原样保存，一个像素不差", "Exact, pixel for pixel")
            },
        );
        label(c, 7, tr("复制的同时也存一份", "Also save what I copy"), "");
        label(c, 8, tr("开机自动启动", "Start with the computer"), "");
        label(c, 9, tr("语言", "Language"), "");
        label(c, 10, tr("外观", "Appearance"), "");
        for i in [5, 9] {
            let r = self.row(i).offset(o.x, o.y);
            c.fill_rect(rect(r.x, r.y - self.u(6.0), r.w, 1), t.line);
        }
        let all_controls = self.controls(f);
        for group in [|s: &Set| matches!(s, Set::Jpeg(_)), |s: &Set| matches!(s, Set::Language(_)), |s: &Set| matches!(s, Set::Theme(_))] {
            let r = all_controls.iter().filter(|c| group(&c.0)).fold(Rect::EMPTY, |a, c| a.union(&c.1));
            c.fill_rrect(r.offset(o.x, o.y), 8.0 * s, t.hover);
        }
        for (set, r, text, on) in all_controls {
            let r = r.offset(o.x, o.y);
            let hot = self.hover == Some(set);
            match set {
                Set::Close => {
                    if hot {
                        c.fill_rrect(r, 8.0 * s, t.hover);
                    }
                    icon(c, Icon::Close, r, self.u(18.0), t.faint);
                }
                Set::ClearKey(_) => icon(c, Icon::Close, r, self.u(13.0), if hot { t.text } else { t.faint }),
                Set::Copies | Set::Autostart => {
                    let track: Color = if on { t.accent } else { mix(t.panel, t.text, 60) };
                    c.fill_rrect(r, r.h as f32 / 2.0, track);
                    let k = r.h as f32 / 2.0;
                    let x = if on { r.right() as f32 - k } else { r.x as f32 + k };
                    c.circle(x, r.y as f32 + k, k - 2.5 * s, 0xFFFFFFFF);
                }
                Set::Key(i) => {
                    c.fill_rrect(r, 7.0 * s, if on { t.soft_accent } else { t.hover });
                    if on || hot {
                        c.stroke_rrect(r, 7.0 * s, 1.0, if on { t.accent } else { mix(t.panel, t.text, 70) });
                    }
                    let set = self.config.keys[i].is_some();
                    let ink = if self.taken[i] {
                        0xFFE5484D
                    } else if on {
                        t.accent
                    } else if set {
                        t.text
                    } else {
                        t.faint
                    };
                    f.put_centered(c, &text, r, 13.5 * s, ink);
                }
                Set::Folder => {
                    c.fill_rrect(r, 7.0 * s, if hot { t.line } else { t.hover });
                    f.put_centered(c, &text, r, 13.5 * s, t.text);
                }
                _ => {
                    if on {
                        c.fill_rrect(r.grow(-self.u(2.0)), 6.0 * s, t.soft_accent);
                    }
                    f.put_centered(
                        c,
                        &text,
                        r,
                        13.5 * s,
                        if on {
                            t.accent
                        } else if hot {
                            t.text
                        } else {
                            t.faint
                        },
                    );
                }
            }
        }
        let foot = if self.note.is_empty() {
            concat!("Jie ", env!("CARGO_PKG_VERSION")).to_string() + tr("，不联网，不收集任何东西", ", never goes online, collects nothing")
        } else {
            self.note.clone()
        };
        let y = all.bottom() - self.u(34.0);
        f.put(c, &foot, (o.x + self.u(26.0)) as f32, y, 12.0 * s, if self.note.is_empty() { t.faint } else { 0xFFE5484D });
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
