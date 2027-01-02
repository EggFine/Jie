//! Recording the screen: what is remembered between two times, and the bar that leads
//! through it.

use crate::annot::{Annot, Kind, Scene, Stroke, fp};
use crate::canvas::{Canvas, Mask, Path, mix, with_alpha};
use crate::config::Hotkey;
use crate::geom::{Point, Rect, rect};
use crate::image::Image;
use crate::input::{Button, Input, Key};
use crate::stops::{self, Stop, View};
use crate::text::Fonts;
use crate::ui::{Icon, icon, theme, tr};
use std::rc::Rc;

#[derive(Clone, PartialEq, Debug)]
pub struct Film {
    pub fps: u8,
    pub pointer: bool,
    /// What the computer plays, and what is said.
    pub system: bool,
    pub mic: bool,
    pub camera: bool,
    /// Rings where the mouse is pressed, and the keys that are.
    pub clicks: bool,
    pub keys: bool,
    pub hevc: bool,
    /// Seconds to count down before it begins.
    pub count: u8,
    /// Seconds that are always kept, so that they can be saved after something has
    /// happened; 0 for none.
    pub last: u8,
    pub bubble: Bubble,
}

/// The small window with the camera.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bubble {
    /// Its side, before the scale of the screen.
    pub side: u16,
    pub square: bool,
    /// Turned round, as people know themselves from mirrors.
    pub mirror: bool,
    /// Where it lies in the room that the area leaves it, in thousandths.
    pub at: (u16, u16),
}

impl Default for Bubble {
    fn default() -> Bubble {
        Bubble { side: 180, square: false, mirror: true, at: (25, 965) }
    }
}

impl Bubble {
    pub fn rect(&self, area: Rect, scale: f32) -> Rect {
        let side = ((self.side as f32 * scale) as i32).min(area.w).min(area.h);
        let way = |free: i32, k: u16| (free as i64 * k as i64 / 1000) as i32;
        rect(area.x + way(area.w - side, self.at.0), area.y + way(area.h - side, self.at.1), side, side)
    }

    /// Remember that it lies here now.
    pub fn moved(&mut self, r: Rect, area: Rect) {
        let part = |x: i32, free: i32| if free < 1 { 0 } else { (x.clamp(0, free) as i64 * 1000 / free as i64) as u16 };
        self.at = (part(r.x - area.x, area.w - r.w), part(r.y - area.y, area.h - r.h));
    }

    fn from_word(s: &str) -> Option<Bubble> {
        let n: Vec<u16> = s.split(',').map_while(|n| n.parse().ok()).collect();
        let [side, square, mirror, x, y] = n[..] else { return None };
        Some(Bubble { side: side.clamp(SIDES.0, SIDES.1), square: square == 1, mirror: mirror == 1, at: (x.min(1000), y.min(1000)) })
    }
}

/// How small and how large the camera's window can be.
pub const SIDES: (u16, u16) = (80, 480);

/// The shape of the camera's window: a white edge, and the picture inside it.
pub struct Glass {
    edge: Image,
    hole: Mask,
}

impl Glass {
    pub fn new(side: i32, square: bool, scale: f32) -> Glass {
        let s = side as f32;
        let (round, w) = (if square { 18.0 * scale } else { s / 2.0 }, 3.0 * scale);
        let mut edge = Image::new(side, side);
        Canvas::on(&mut edge, Point::default()).fill_rrect(rect(0, 0, side, side), round, 0xFFFF_FFFF);
        let mut p = Path::new();
        p.rrect(w, w, s - w, s - w, round - w, false);
        Glass { edge, hole: p.to_mask() }
    }

    /// The middle of a picture of the camera behind it.
    pub fn show(&self, pic: &Image, mirror: bool) -> Image {
        let n = pic.w.min(pic.h);
        let side = self.edge.w;
        let mut pic = pic.crop(rect((pic.w - n) / 2, (pic.h - n) / 2, n, n)).resized(side, side);
        if mirror {
            pic = pic.flip_h();
        }
        let mut out = self.edge.clone();
        let b = self.hole.r;
        for y in b.y.max(0)..b.bottom().min(side) {
            let from = pic.row(y);
            for (x, a) in self.hole.row(y).iter().enumerate() {
                let x = b.x as usize + x;
                if *a > 0
                    && let (Some(d), Some(s)) = (out.row_mut(y).get_mut(x), from.get(x))
                {
                    *d = mix(*d, *s | 0xFF00_0000, *a as u32);
                }
            }
        }
        out
    }
}

pub const SPEEDS: [u8; 5] = [15, 24, 30, 60, 120];
pub const LASTS: [u8; 4] = [0, 15, 30, 60];

impl Default for Film {
    fn default() -> Film {
        Film {
            fps: 30,
            pointer: true,
            system: true,
            mic: false,
            camera: false,
            clicks: true,
            keys: false,
            hevc: false,
            count: 3,
            last: 0,
            bubble: Bubble::default(),
        }
    }
}

impl Film {
    fn flags(&mut self) -> [(char, &mut bool); 7] {
        [
            ('p', &mut self.pointer),
            ('s', &mut self.system),
            ('m', &mut self.mic),
            ('v', &mut self.camera),
            ('c', &mut self.clicks),
            ('k', &mut self.keys),
            ('h', &mut self.hevc),
        ]
    }

    pub fn to_line(&self) -> String {
        let on: String = self.clone().flags().iter().filter(|f| *f.1).map(|f| f.0).collect();
        let b = self.bubble;
        format!("{} {} {} -{on} {},{},{},{},{}", self.fps, self.count, self.last, b.side, b.square as u8, b.mirror as u8, b.at.0, b.at.1)
    }

    pub fn from_line(s: &str) -> Option<Film> {
        let v: Vec<&str> = s.split_whitespace().collect();
        let [fps, count, last, on, ref more @ ..] = v[..] else { return None };
        let mut f = Film::default();
        f.fps = fps.parse().ok().filter(|f| SPEEDS.contains(f))?;
        f.count = count.parse().ok().filter(|c| *c <= 10)?;
        f.last = last.parse().ok().filter(|l| LASTS.contains(l))?;
        for (c, b) in f.flags() {
            *b = on.contains(c);
        }
        f.bubble = more.first().and_then(|b| Bubble::from_word(b)).unwrap_or_default();
        Some(f)
    }
}

/// "1:02:03", without hours while there are none.
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    match mb {
        0.0..0.95 => format!("{} KB", bytes / 1000),
        0.95..10.0 => format!("{mb:.1} MB"),
        _ => format!("{mb:.0} MB"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BarCmd {
    System,
    Mic,
    Camera,
    Clicks,
    Keys,
    Pointer,
    Speed,
    Start,
    Close,
    Pause,
    /// Throw away what there is and begin anew.
    Again,
    Draw,
    Pen(Nib),
    Ink,
    Undo,
    Wipe,
    Stop,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    /// Nothing runs yet: choose what goes in.
    Ready,
    /// Counting down, and until the first picture is there.
    Soon,
    Running,
    Paused,
    /// The file is being finished.
    Ending,
}

pub struct Bar {
    pub scale: f32,
    pub film: Film,
    pub stage: Stage,
    /// Pixels of the area.
    pub area: (i32, i32),
    pub at: u64,
    pub bytes: u64,
    /// How loud the computer and the microphone are, out of a hundred.
    pub loud: [u8; 2],
    /// Drawing on the screen, and with what.
    pub drawing: Option<(Nib, u32)>,
    pub hover: Option<BarCmd>,
}

pub const RED: u32 = 0xFFE5484D;

impl Bar {
    fn u(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    /// Everything on it from left to right: what it does, its picture, its width.
    fn parts(&self) -> Vec<(BarCmd, Icon, f32)> {
        use BarCmd::*;
        if self.stage == Stage::Ready {
            vec![
                (System, Icon::Speaker, 34.0),
                (Mic, Icon::Mic, 34.0),
                (Camera, Icon::Webcam, 34.0),
                (Clicks, Icon::Click, 34.0),
                (Keys, Icon::Keys, 34.0),
                (Pointer, Icon::Through, 34.0),
                (Speed, Icon::Film, 54.0),
                (Start, Icon::Record, 92.0),
                (Close, Icon::Close, 34.0),
            ]
        } else {
            let mut v = vec![(Draw, Icon::Pen, 34.0)];
            if self.drawing.is_some() {
                v.extend(NIBS.map(|(n, ic)| (Pen(n), ic, 30.0)));
                v.extend([(Ink, Icon::Solid, 30.0), (Undo, Icon::Undo, 30.0), (Wipe, Icon::Trash, 30.0)]);
            }
            v.extend([
                (Pause, if self.stage == Stage::Paused { Icon::Record } else { Icon::Pause }, 34.0),
                (Again, Icon::Turn, 34.0),
                (Close, Icon::Close, 34.0),
                (Stop, Icon::Stop, 84.0),
            ]);
            v
        }
    }

    const INFO: f32 = 172.0;
    const HIGH: f32 = 46.0;

    pub fn size(&self) -> (i32, i32) {
        let w: f32 = self.parts().iter().map(|p| p.2 + 4.0).sum();
        (self.u(Bar::INFO + w + 8.0), self.u(Bar::HIGH))
    }

    fn places(&self) -> Vec<(BarCmd, Icon, Rect)> {
        let mut x = Bar::INFO;
        let mut out = Vec::new();
        for (cmd, ic, w) in self.parts() {
            out.push((cmd, ic, rect(self.u(x), self.u(6.0), self.u(w), self.u(34.0))));
            x += w + 4.0;
        }
        out
    }

    pub fn at(&self, p: Point) -> Option<BarCmd> {
        self.places().iter().find(|b| b.2.contains(p)).map(|b| b.0).filter(|c| match self.stage {
            Stage::Ending => false,
            Stage::Soon => *c == BarCmd::Close,
            _ => true,
        })
    }

    fn is_on(&self, c: BarCmd) -> Option<bool> {
        let f = &self.film;
        Some(match c {
            BarCmd::System => f.system,
            BarCmd::Mic => f.mic,
            BarCmd::Camera => f.camera,
            BarCmd::Clicks => f.clicks,
            BarCmd::Keys => f.keys,
            BarCmd::Pointer => f.pointer,
            BarCmd::Draw => self.drawing.is_some(),
            BarCmd::Pen(n) => self.drawing.is_some_and(|d| d.0 == n),
            _ => return None,
        })
    }

    /// What the thing under the pointer does.
    fn words(&self, c: BarCmd) -> String {
        let what = self.name(c);
        match self.is_on(c) {
            Some(on) if !matches!(c, BarCmd::Pen(_)) => format!("{what}{}{}", tr("：", ": "), if on { tr("开", "on") } else { tr("关", "off") }),
            _ => what,
        }
    }

    fn name(&self, c: BarCmd) -> String {
        match c {
            BarCmd::System => tr("电脑的声音", "Sound of the computer"),
            BarCmd::Mic => tr("麦克风", "Microphone"),
            BarCmd::Camera => tr("摄像头小窗", "Camera"),
            BarCmd::Clicks => tr("点击时画圈", "Rings at clicks"),
            BarCmd::Keys => tr("显示按键", "Show keys"),
            BarCmd::Pointer => tr("录进鼠标", "Mouse pointer"),
            BarCmd::Speed => return format!("{} {}", self.film.fps, tr("帧每秒，点一下换", "pictures a second")),
            BarCmd::Start => tr("开始", "Begin"),
            BarCmd::Close if self.stage == Stage::Ready => tr("不录了", "Close"),
            BarCmd::Close => tr("扔掉这一段", "Throw it away"),
            BarCmd::Pause if self.stage == Stage::Paused => tr("继续录", "Go on"),
            BarCmd::Pause => tr("暂停", "Pause"),
            BarCmd::Again => tr("从头重录", "Begin anew"),
            BarCmd::Draw => tr("在画面上画", "Draw on the screen"),
            BarCmd::Pen(Nib::Pen) => tr("画笔", "Pen"),
            BarCmd::Pen(Nib::Arrow) => tr("箭头", "Arrow"),
            BarCmd::Pen(Nib::Frame) => tr("方框", "Rectangle"),
            BarCmd::Pen(Nib::Marker) => tr("荧光笔", "Highlighter"),
            BarCmd::Ink => tr("换颜色", "Another colour"),
            BarCmd::Undo => tr("撤销一笔", "Undo"),
            BarCmd::Wipe => tr("全擦掉", "Wipe it all"),
            BarCmd::Stop => tr("录完了", "Finish"),
        }
        .into()
    }

    pub fn paint(&self, c: &mut Canvas, f: &Fonts) {
        let t = theme();
        let s = self.scale;
        let all = c.bounds;
        c.fill_rect(all, t.panel);
        c.frame(all, 1, mix(t.panel, t.text, 45));
        let mid = |px: f32| all.y + (all.h - f.metrics(px).1 as i32) / 2;
        let x = all.x + self.u(14.0);
        let wide = self.u(Bar::INFO - 22.0) as f32;
        let px = 13.0 * s;
        if let Some(h) = self.hover {
            f.put(c, &f.fit(&self.words(h), wide, px), x as f32, mid(px), px, t.text);
        } else if self.stage == Stage::Ready {
            f.put(c, &format!("{} × {}", self.area.0, self.area.1), x as f32, mid(px), px, t.faint);
        } else if matches!(self.stage, Stage::Soon | Stage::Ending) {
            let text = if self.stage == Stage::Soon { tr("马上开始", "About to begin") } else { tr("正在存…", "Saving…") };
            f.put(c, text, x as f32, mid(px), px, t.faint);
        } else {
            let d = self.u(9.0);
            let dot = rect(x, all.y + (all.h - d) / 2, d, d);
            // A dot that comes and goes, and rests in a pause.
            let lit = self.stage == Stage::Running && (self.at / 500).is_multiple_of(2);
            c.fill_rrect(dot, d as f32 / 2.0, if lit { RED } else { mix(t.panel, RED, 90) });
            let time = clock(self.at);
            f.put(c, &time, (x + self.u(17.0)) as f32, mid(15.0 * s), 15.0 * s, t.text);
            let w = f.width(&time, 15.0 * s) + 27.0 * s;
            f.put(c, &size(self.bytes), x as f32 + w, mid(12.0 * s), 12.0 * s, t.faint);
        }
        // How loud it is. The microphone is heard before anything is recorded, so that nobody
        // finds out afterwards that it was off.
        let heard = [self.film.system && self.stage != Stage::Ready, self.film.mic];
        if !matches!(self.stage, Stage::Soon | Stage::Ending) {
            for (i, loud) in self.loud.into_iter().enumerate().filter(|l| heard[l.0]) {
                let y = all.bottom() - self.u(5.0) - i as i32 * self.u(4.0);
                let room = self.u(Bar::INFO - 30.0);
                c.fill_rect(rect(x, y, room, self.u(2.0)), t.hover);
                c.fill_rect(rect(x, y, room * loud.min(100) as i32 / 100, self.u(2.0)), t.accent);
            }
        }
        for (cmd, ic, r) in self.places() {
            let r = r.offset(all.x, all.y);
            let hot = self.hover == Some(cmd);
            match cmd {
                BarCmd::Start | BarCmd::Stop => {
                    let back = if cmd == BarCmd::Start { RED } else { t.accent };
                    c.fill_rrect(r, 8.0 * s, if hot { mix(back, t.text, 30) } else { back });
                    icon(c, ic, rect(r.x + self.u(6.0), r.y, self.u(24.0), r.h), self.u(16.0), 0xFFFFFFFF);
                    let text = if cmd == BarCmd::Start { tr("开始录", "Record") } else { tr("完成", "Finish") };
                    f.put_centered(c, text, rect(r.x + self.u(24.0), r.y, r.w - self.u(28.0), r.h), 13.5 * s, 0xFFFFFFFF);
                    continue;
                }
                BarCmd::Speed => {
                    c.fill_rrect(r, 8.0 * s, if hot { t.line } else { t.hover });
                    f.put_centered(c, &format!("{} fps", self.film.fps), r, 12.5 * s, t.text);
                    continue;
                }
                BarCmd::Ink => {
                    let ink = self.drawing.map_or(RED, |d| d.1);
                    c.circle(r.center().x as f32, r.center().y as f32, if hot { 9.0 } else { 7.5 } * s, mix(t.panel, t.text, 60));
                    c.circle(r.center().x as f32, r.center().y as f32, if hot { 8.0 } else { 6.5 } * s, ink);
                    continue;
                }
                _ => {}
            }
            let on = self.is_on(cmd);
            if on == Some(true) {
                c.fill_rrect(r, 8.0 * s, t.soft_accent);
            } else if hot {
                c.fill_rrect(r, 8.0 * s, t.hover);
            }
            let ink = match on {
                Some(true) => t.accent,
                Some(false) if !hot => t.faint,
                _ if cmd == BarCmd::Close => RED,
                _ => t.text,
            };
            icon(c, ic, r, self.u(18.0), ink);
        }
    }
}

// ---- drawing on what is recorded ------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Nib {
    Pen,
    Arrow,
    Frame,
    Marker,
}

const NIBS: [(Nib, Icon); 4] = [(Nib::Pen, Icon::Brush), (Nib::Arrow, Icon::Arrow), (Nib::Frame, Icon::Rect), (Nib::Marker, Icon::Marker)];
pub const INKS: [u32; 5] = [0xFFEF3340, 0xFFFFC917, 0xFF1FBF6B, 0xFF2F80ED, 0xFFFFFFFF];

/// Lines over the living screen.
pub struct Sketch {
    pub nib: Nib,
    pub ink: u32,
    size: f32,
    marks: Vec<Rc<Annot>>,
    busy: bool,
}

impl Sketch {
    pub fn new(scale: f32) -> Sketch {
        Sketch { nib: Nib::Pen, ink: INKS[0], size: 4.0 * scale, marks: Vec::new(), busy: false }
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    fn room(a: &Annot) -> Rect {
        a.bounds(None).grow(3)
    }

    /// What changed on the screen by it.
    pub fn input(&mut self, i: &Input) -> Option<Rect> {
        match *i {
            Input::Down { at, button: Button::Left, .. } => {
                let p = fp(at);
                let (wide, see) = (self.size * 4.0, with_alpha(self.ink, 110));
                let (kind, color, size) = match self.nib {
                    Nib::Pen => (Kind::Pen { stroke: Rc::new(Stroke::default()) }, self.ink, self.size),
                    Nib::Marker => (Kind::Pen { stroke: Rc::new(Stroke::default()) }, see, wide),
                    Nib::Arrow => (Kind::Arrow { a: p, b: p, bend: 0.0, head: true }, self.ink, self.size * 1.3),
                    Nib::Frame => (Kind::Rect { a: p, b: p, filled: false }, self.ink, self.size),
                };
                self.marks.push(Rc::new(Annot::new(kind, color, size)));
                self.busy = true;
                self.pull(at, false)
            }
            Input::Move(at, _) if self.busy => self.pull(at, false),
            Input::Up { at, button: Button::Left, .. } if self.busy => {
                self.busy = false;
                self.pull(at, true)
            }
            Input::Down { button: Button::Right, .. } => self.undo(),
            _ => None,
        }
    }

    fn pull(&mut self, at: Point, last: bool) -> Option<Rect> {
        let a = Rc::make_mut(self.marks.last_mut()?);
        let (old, size, p) = (Self::room(a), a.size, fp(at));
        let new = match &mut a.kind {
            Kind::Pen { stroke } => {
                let s = Rc::make_mut(stroke);
                let r = s.add(p, size / 2.0);
                if last {
                    s.finish(p, size / 2.0);
                    a.touch();
                    return Some(Self::room(a));
                }
                a.touch();
                return Some(r.grow(2));
            }
            Kind::Arrow { b, .. } | Kind::Rect { b, .. } => {
                *b = p;
                a.touch();
                Self::room(a)
            }
            _ => old,
        };
        if last && a.is_tiny() {
            self.marks.pop();
        }
        Some(old.union(&new))
    }

    pub fn undo(&mut self) -> Option<Rect> {
        self.busy = false;
        self.marks.pop().map(|a| Self::room(&a))
    }

    pub fn wipe(&mut self) -> Option<Rect> {
        self.busy = false;
        self.marks.drain(..).map(|a| Self::room(&a)).reduce(|a, b| a.union(&b))
    }

    pub fn next_ink(&mut self) {
        let n = INKS.iter().position(|i| *i == self.ink).unwrap_or(0);
        self.ink = INKS[(n + 1) % INKS.len()];
    }

    /// On an empty ground. While drawing that is not quite empty, for some systems let
    /// clicks fall through what is.
    pub fn paint(&self, c: &mut Canvas, f: &Fonts, holds: bool) {
        c.clear(c.clip, if holds { 0x01000000 } else { 0 });
        let sc = Scene { fonts: f, base: &|_| 0, all: &[] };
        for a in &self.marks {
            if c.sees(Self::room(a)) {
                a.paint(c, &sc);
            }
        }
    }
}

// ---- small things that appear over the picture ------------------------------------------

/// Around a click: `t` from 0 to 1 after it was let go, and 0 while it is held.
pub fn ring(c: &mut Canvas, at: Point, scale: f32, t: f32, other: bool) {
    c.clear(c.clip, 0);
    let ink = if other { INKS[3] } else { INKS[1] };
    let a = (1.0 - t) * 255.0;
    let (r, w) = ((13.0 + 13.0 * t) * scale, 3.0 * scale);
    let b = rect((at.x as f32 - r) as i32, (at.y as f32 - r) as i32, (r * 2.0) as i32, (r * 2.0) as i32);
    c.fill_rrect(b, r, with_alpha(ink, (a * 0.35) as u32));
    c.stroke_rrect(b, r, w, with_alpha(ink, (a * 0.95) as u32));
}

/// The radius that a ring takes at most.
pub fn ring_room(scale: f32) -> i32 {
    (30.0 * scale) as i32
}

/// What a pressed key is called on the screen, with what is held beside it.
pub fn press_name(h: &Hotkey) -> String {
    let word = match h.key {
        Key::Esc => "Esc",
        Key::Enter => "Enter",
        Key::Tab => "Tab",
        Key::Back => "Backspace",
        Key::Delete => "Delete",
        Key::Left => "←",
        Key::Right => "→",
        Key::Up => "↑",
        Key::Down => "↓",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        _ => "",
    };
    h.show() + word
}

/// For the tray while something is recorded: red, and with a press it ends.
pub fn stop_image(size: i32) -> Image {
    let mut img = Image::new(size, size);
    let s = size as f32;
    let mut c = Canvas::on(&mut img, Point::default());
    c.circle(s / 2.0, s / 2.0, s / 2.0, RED);
    let n = (s * 0.19).round() as i32;
    c.fill_rrect(rect(size / 2 - n, size / 2 - n, size - (size / 2 - n) * 2, size - (size / 2 - n) * 2), s * 0.06, 0xFFFF_FFFF);
    img
}

/// Keys that are pressed, in a box of this size.
pub fn keys_size(f: &Fonts, text: &str, scale: f32) -> (i32, i32) {
    ((f.width(text, 22.0 * scale) + 36.0 * scale) as i32, (46.0 * scale) as i32)
}

pub fn paint_keys(c: &mut Canvas, f: &Fonts, text: &str, scale: f32) {
    c.clear(c.clip, 0);
    let r = c.bounds;
    c.fill_rrect(r, 11.0 * scale, 0xD0181B20);
    f.put_centered(c, text, r, 22.0 * scale, 0xFFFFFFFF);
}

pub fn count_size(scale: f32) -> i32 {
    (132.0 * scale) as i32
}

pub fn paint_count(c: &mut Canvas, f: &Fonts, n: u8, scale: f32) {
    c.clear(c.clip, 0);
    let r = c.bounds;
    c.fill_rrect(r, r.w as f32 / 2.0, 0xC8181B20);
    f.put_centered(c, &n.to_string(), r, 68.0 * scale, 0xFFFFFFFF);
}

impl View for Bar {
    fn stops(&self, _: &Fonts) -> Vec<Stop> {
        let one = |(cmd, _, r): (BarCmd, Icon, Rect)| {
            let on = self.is_on(cmd);
            Stop::new(if on.is_some() { stops::Kind::Toggle } else { stops::Kind::Button }, r, self.name(cmd))
                .on(on == Some(true))
                .off(self.at(r.center()).is_none())
        };
        self.places().into_iter().map(one).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembered() {
        let f = Film { fps: 60, mic: true, clicks: false, last: 30, ..Film::default() };
        assert_eq!(Film::from_line(&f.to_line()), Some(f.clone()));
        assert_eq!(Film::from_line("99 3 0 -p"), None);
        assert_eq!(Film::from_line("30 3 0 -psc"), Some(Film::default()));
        let mut b = Bubble { side: 200, square: true, mirror: false, at: (0, 1000) };
        let (area, r) = (rect(100, 50, 800, 600), rect(300, 90, 400, 400));
        assert_eq!(b.rect(area, 2.0), rect(100, 250, 400, 400));
        b.moved(r, area);
        assert_eq!(b.rect(area, 2.0), r);
        let f = Film { bubble: b, ..f };
        assert_eq!(Film::from_line(&f.to_line()), Some(f));
        assert_eq!((clock(3_723_000).as_str(), clock(61_000).as_str()), ("1:02:03", "01:01"));
    }

    #[test]
    fn camera_behind_glass() {
        let mut pic = Image::filled(64, 48, 0xFF00_00FF);
        (0..48).for_each(|y| pic.row_mut(y)[..32].fill(0xFFFF_0000));
        let round = Glass::new(100, false, 1.0);
        let a = round.show(&pic, false);
        assert_eq!((a.get(0, 0), a.get(1, 50), a.get(30, 50), a.get(70, 50)), (0, 0xFFFF_FFFF, 0xFFFF_0000, 0xFF00_00FF));
        assert_eq!(round.show(&pic, true).get(30, 50), 0xFF00_00FF);
        assert_eq!(Glass::new(100, true, 1.0).show(&pic, false).get(8, 8), 0xFFFF_0000);
    }
}
