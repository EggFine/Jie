//! The window that opens once something was recorded: look at it, shorten it, keep a part of
//! the picture, and say what to make of it.

use crate::canvas::{Canvas, mix, with_alpha};
use crate::film::{RED, size};
use crate::geom::{Point, Rect, pt, rect};
use crate::image::Image;
use crate::input::{Button, Cursor, Input, Key};
use crate::look::{Dress, Look, Paper, tone_of};
use crate::stops::{Kind, Stop, View};
use crate::text::Fonts;
use crate::ui::{Icon, icon, theme, tr};
use std::rc::Rc;

/// What a film can become.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Out {
    Mp4,
    Hevc,
    Mov,
    /// Like HEVC, and see-through: only Macs make it.
    Clear,
    Gif,
    Webp,
    Apng,
    M4a,
    Wav,
}

pub const OUTS: [Out; 9] = [Out::Mp4, Out::Hevc, Out::Mov, Out::Clear, Out::Gif, Out::Webp, Out::Apng, Out::M4a, Out::Wav];

impl Out {
    pub fn ext(self) -> &'static str {
        match self {
            Out::Mp4 | Out::Hevc => "mp4",
            Out::Mov | Out::Clear => "mov",
            Out::Gif => "gif",
            Out::Webp => "webp",
            Out::Apng => "png",
            Out::M4a => "m4a",
            Out::Wav => "wav",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Out::Hevc => "hevc",
            Out::Apng => "apng",
            Out::Clear => "clear",
            o => o.ext(),
        }
    }

    pub fn from_code(s: &str) -> Option<Out> {
        OUTS.into_iter().find(|o| o.code() == s)
    }

    fn name(self) -> &'static str {
        match self {
            Out::Mp4 => "MP4",
            Out::Hevc => "HEVC",
            Out::Mov => "MOV",
            Out::Clear => tr("透明 HEVC", "Clear HEVC"),
            Out::Gif => "GIF",
            Out::Webp => "WebP",
            Out::Apng => "APNG",
            Out::M4a => tr("只要声音 M4A", "Sound M4A"),
            Out::Wav => "WAV",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Out::Mp4 => tr("哪里都能放", "Plays everywhere"),
            Out::Hevc => {
                tr("画面动得多时比 MP4 小，旧电脑和网页可能放不了", "Smaller than MP4 where much moves; old computers and web pages may not play it")
            }
            Out::Mov => tr("给剪辑软件用，画质最好，背景可以透明，文件很大", "For editing programs: best picture, can be see-through, very large"),
            Out::Clear => tr(
                "背景可以透明，比 MOV 小得多，苹果的设备和浏览器能放",
                "Can be see-through, much smaller than MOV, for Apple's devices and browser",
            ),
            Out::Gif => tr("到处都能贴的动图，颜色少，没有声音", "Goes everywhere, few colours, no sound"),
            Out::Webp => tr("动图，清楚又小，背景可以透明，没有声音", "Moving picture, sharp and small, can be see-through, no sound"),
            Out::Apng => tr("动图，一点不损失，背景可以透明，没有声音", "Moving picture without any loss, can be see-through, no sound"),
            Out::M4a => tr("只存声音", "Only the sound"),
            Out::Wav => tr("只存声音，不压缩", "Only the sound, not squeezed"),
        }
    }

    /// Without see-through parts.
    pub fn is_flat(self) -> bool {
        matches!(self, Out::Mp4 | Out::Hevc | Out::Gif)
    }

    pub fn is_sound(self) -> bool {
        matches!(self, Out::M4a | Out::Wav)
    }

    /// Without sound.
    fn is_mute(self) -> bool {
        matches!(self, Out::Gif | Out::Webp | Out::Apng)
    }
}

/// Everything that can be chosen.
#[derive(Clone, PartialEq, Debug)]
pub struct Choice {
    /// Thousandths of a second.
    pub from: u64,
    pub to: u64,
    pub crop: Option<Rect>,
    /// In hundredths, like the loudness of the computer and the microphone, and the size.
    pub speed: u32,
    pub loud: [u32; 2],
    pub scale: u32,
    pub out: Out,
    /// How many megabytes it may have; 0 for any.
    pub most: u8,
    pub dress: Dress,
}

pub const SPEEDS: [u32; 6] = [50, 100, 125, 150, 200, 400];
pub const SCALES: [u32; 3] = [100, 75, 50];
/// Megabytes: many mail boxes and chats take no more.
pub const MOSTS: [u8; 2] = [10, 25];

impl Choice {
    pub fn new(long: u64, out: Out) -> Choice {
        Choice { from: 0, to: long, crop: None, speed: 100, loud: [100, 100], scale: 100, out, most: 0, dress: Dress::Plain }
    }

    pub fn to_line(&self) -> String {
        let r = self.crop.unwrap_or_default();
        let n = [
            self.from,
            self.to,
            r.x as u64,
            r.y as u64,
            r.w as u64,
            r.h as u64,
            self.speed as u64,
            self.loud[0] as u64,
            self.loud[1] as u64,
            self.scale as u64,
            self.most as u64,
            self.dress as u64,
        ];
        let n: Vec<String> = n.iter().map(|n| n.to_string()).collect();
        format!("{} {}", self.out.code(), n.join(" "))
    }

    pub fn from_line(s: &str) -> Option<Choice> {
        let mut w = s.split(' ');
        let out = Out::from_code(w.next()?)?;
        let n: Vec<i64> = w.map_while(|n| n.parse().ok()).collect();
        let [from, to, x, y, cw, ch, speed, a, b, scale, most, dress] = n[..] else { return None };
        let crop = rect(x as i32, y as i32, cw as i32, ch as i32);
        Some(Choice {
            from: from as u64,
            to: to as u64,
            crop: (cw > 0 && ch > 0).then_some(crop),
            speed: speed.clamp(25, 800) as u32,
            loud: [a, b].map(|l| l.clamp(0, 200) as u32),
            scale: scale.clamp(10, 100) as u32,
            out,
            most: most.clamp(0, 255) as u8,
            dress: [Dress::Plain, Dress::Clear, Dress::Back].into_iter().find(|d| *d as i64 == dress)?,
        })
    }
}

/// Something to press.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spot {
    Close,
    Play,
    /// On the line of time, and its two ends.
    Time,
    From,
    To,
    Speed(u32),
    Loud(usize),
    Crop,
    Uncrop,
    Dress(Dress),
    Scale(u32),
    Out(Out),
    Most(u8),
    Delete,
    Again,
    Folder,
    Share,
    Drag,
    Copy,
    Save,
    /// The part of the picture that stays: which sides move, left and right, top and bottom.
    Side(i8, i8),
    Inside,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Want {
    Repaint,
    /// Move the window.
    Move,
    Close,
    /// Another picture, at `now`.
    Look,
    /// The picture is to come in another size, or another part of it.
    View,
    Play,
    Halt,
    Delete,
    Again,
    Folder,
    Share,
    Drag,
    Copy,
    Save,
    /// Stop making it.
    Stop,
}

enum Grab {
    Time,
    From,
    To,
    Loud(usize, Rect),
    /// Which sides, where the pointer was, and the part as it was.
    Crop((i8, i8), Point, Rect),
}

pub struct Cutter {
    pub scale: f32,
    pub size: (i32, i32),
    pub name: String,
    pub bytes: u64,
    /// The film's own size, and how long it is.
    pub film: (i32, i32),
    pub long: u64,
    /// Which sounds there are: of the computer, and of the microphone.
    pub sounds: [bool; 2],
    pub now: u64,
    pub playing: bool,
    pub choice: Choice,
    pub look: Look,
    pub paper: Option<Rc<Paper>>,
    /// What the system can write.
    pub can: Vec<Out>,
    pub can_share: bool,
    pub again: bool,
    /// How far the making is, in hundredths.
    /// How much of it in hundredths, and how many bytes it will take; 0 while that is unknown.
    pub work: Option<(u32, u64)>,
    pub note: String,
    pub cropping: bool,
    pub strip: Vec<Option<Image>>,
    pic: Option<Image>,
    pub tone: Option<u32>,
    hover: Option<Spot>,
    grab: Option<Grab>,
    /// As it was recorded; when nothing is changed there is nothing to make.
    first: Choice,
}

/// How many small pictures lie along the line of time.
pub const STRIP: usize = 12;
const EDGE: f32 = 20.0;
const ROW: f32 = 38.0;

impl Cutter {
    pub fn new(scale: f32, size: (i32, i32), name: String, film: (i32, i32), long: u64, sounds: [bool; 2], hevc: bool) -> Cutter {
        let choice = Choice::new(
            long,
            if film.0 == 0 {
                Out::M4a
            } else if hevc {
                Out::Hevc
            } else {
                Out::Mp4
            },
        );
        Cutter {
            scale,
            size,
            name,
            bytes: 0,
            film,
            long,
            sounds,
            now: 0,
            playing: false,
            first: choice.clone(),
            choice,
            look: Look::default(),
            paper: None,
            can: Vec::new(),
            can_share: false,
            again: false,
            work: None,
            note: String::new(),
            cropping: false,
            strip: vec![None; STRIP],
            pic: None,
            tone: None,
            hover: None,
            grab: None,
        }
    }

    fn u(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    pub fn is_changed(&self) -> bool {
        self.choice != self.first
    }

    /// How long the new film is.
    pub fn new_long(&self) -> u64 {
        (self.choice.to - self.choice.from) * 100 / self.choice.speed as u64
    }

    pub fn show(&mut self, now: Option<u64>, pic: Image) {
        if self.tone.is_none() {
            self.tone = Some(tone_of(pic.rect(), &|p| pic.get(p.x, p.y)));
        }
        if let Some(n) = now {
            self.now = n;
        }
        self.pic = Some(pic);
    }

    pub fn picture(&self) -> Option<&Image> {
        self.pic.as_ref()
    }

    // ---- places ----------------------------------------------------------------------------

    fn stage(&self) -> Rect {
        let (w, h) = self.size;
        Rect::from_edges(self.u(EDGE), self.u(50.0), w - self.u(EDGE), h - self.u(246.0))
    }

    /// The look that is seen here: none while the part that stays is chosen.
    fn dressed(&self) -> Option<Look> {
        let on = !self.cropping && self.choice.dress != Dress::Plain && !self.choice.out.is_sound();
        on.then(|| Look { dress: self.choice.dress, ..self.look.clone() })
    }

    /// Where the picture lies, and how many pixels here one of the film is.
    fn screen(&self) -> (Rect, f32) {
        let s = self.stage();
        let (w, h) = match self.choice.crop {
            Some(r) if !self.cropping => (r.w, r.h),
            _ => self.film,
        };
        let (w, h) = (w.max(1), h.max(1));
        let pic = rect(0, 0, w, h);
        let all = self.dressed().map_or(pic, |l| l.outer(pic, self.scale));
        let k = (s.w as f32 / all.w as f32).min(s.h as f32 / all.h as f32).min(self.scale.max(1.0));
        let (pw, ph) = (((w as f32 * k) as i32).max(2), ((h as f32 * k) as i32).max(2));
        let all = self.dressed().map_or(rect(0, 0, pw, ph), |l| l.outer(rect(0, 0, pw, ph), self.scale * k));
        let (x, y) = (s.center().x - all.center().x, s.center().y - all.center().y);
        (rect(x, y, pw, ph), k)
    }

    /// Size in which pictures are wanted, and of which part.
    pub fn view(&self) -> ((i32, i32), Rect) {
        let (r, _) = self.screen();
        let part = self.choice.crop.filter(|_| !self.cropping).unwrap_or(rect(0, 0, self.film.0, self.film.1));
        ((r.w, r.h), part)
    }

    /// Of one small picture on the line of time.
    /// What the film is already.
    pub fn own(&self) -> Out {
        self.first.out
    }

    pub fn strip_size(&self) -> (i32, i32) {
        let t = self.time_line();
        (t.w / STRIP as i32 + 1, t.h)
    }

    fn line_y(&self) -> i32 {
        self.stage().bottom() + self.u(14.0)
    }

    fn time_line(&self) -> Rect {
        let (x, y) = (self.u(EDGE + 64.0), self.line_y());
        Rect::from_edges(x, y, self.size.0 - self.u(EDGE + 130.0), y + self.u(44.0))
    }

    fn x_of(&self, ms: u64) -> i32 {
        let t = self.time_line();
        t.x + (t.w as u64 * ms.min(self.long) / self.long.max(1)) as i32
    }

    fn time_at(&self, x: i32) -> u64 {
        let t = self.time_line();
        (x - t.x).clamp(0, t.w) as u64 * self.long / t.w.max(1) as u64
    }

    /// The part that stays, as it lies on the screen.
    fn crop_box(&self) -> Option<Rect> {
        let (pic, k) = self.screen();
        let r = self.choice.crop.unwrap_or(rect(0, 0, self.film.0, self.film.1));
        let at = |v: i32| (v as f32 * k).round() as i32;
        self.cropping.then(|| Rect::from_edges(pic.x + at(r.x), pic.y + at(r.y), pic.x + at(r.right()), pic.y + at(r.bottom())))
    }

    /// Words and buttons in rows: what each does, where it is, and what it says.
    fn chips(&self, f: &Fonts) -> Vec<(Option<Spot>, Rect, &'static str)> {
        let mut out = Vec::new();
        let px = 13.0 * self.scale;
        let mut x = self.u(EDGE);
        let mut y = self.line_y() + self.u(60.0);
        let high = self.u(28.0);
        let mut word = |x: &mut i32, y: i32, text: &'static str| {
            let w = f.width(text, px) as i32;
            out.push((None, rect(*x, y, w, high), text));
            *x += w + self.u(10.0);
        };
        macro_rules! chip {
            ($spot:expr, $text:expr) => {{
                let text: &'static str = $text;
                let w = f.width(text, px) as i32 + self.u(20.0);
                out.push((Some($spot), rect(x, y, w, high), text));
                x += w + self.u(6.0);
                let _ = x;
            }};
        }
        word(&mut x, y, tr("速度", "Speed"));
        for s in SPEEDS {
            chip!(Spot::Speed(s), ["0.5×", "1×", "1.25×", "1.5×", "2×", "4×"][SPEEDS.iter().position(|v| *v == s).unwrap_or(0)]);
        }
        let both = self.sounds == [true, true];
        for (i, name) in [tr("电脑声音", "Computer"), tr("麦克风", "Microphone")].into_iter().enumerate() {
            if self.sounds[i] {
                x += self.u(18.0);
                let name = if both { name } else { tr("声音", "Sound") };
                let w = f.width(name, px) as i32;
                out.push((None, rect(x, y, w, high), name));
                x += w + self.u(10.0);
                out.push((Some(Spot::Loud(i)), rect(x, y, self.u(96.0), high), ""));
                x += self.u(96.0 + 40.0);
            }
        }
        if self.film.0 > 0 {
            (x, y) = (self.u(EDGE), y + self.u(ROW));
            let w = f.width(tr("画面", "Picture"), px) as i32;
            out.push((None, rect(x, y, w, high), tr("画面", "Picture")));
            x += w + self.u(10.0);
            chip!(Spot::Crop, if self.cropping { tr("裁好了", "Done") } else { tr("裁一部分", "Keep a part") });
            if self.choice.crop.is_some() {
                chip!(Spot::Uncrop, tr("恢复整个画面", "Whole picture"));
            }
            x += self.u(18.0);
            for (d, name) in [
                (Dress::Plain, tr("原样", "As it is")),
                (Dress::Clear, tr("圆角和阴影", "Round corners")),
                (Dress::Back, tr("加底色", "On a backdrop")),
            ] {
                chip!(Spot::Dress(d), name);
            }
            x += self.u(18.0);
            for s in SCALES {
                chip!(
                    Spot::Scale(s),
                    match s {
                        100 => tr("原大小", "Full size"),
                        75 => "75%",
                        _ => "50%",
                    }
                );
            }
        }
        (x, y) = (self.u(EDGE), y + self.u(ROW));
        let w = f.width(tr("存成", "Make"), px) as i32;
        out.push((None, rect(x, y, w, high), tr("存成", "Make")));
        x += w + self.u(10.0);
        for o in &self.can {
            let heard = self.sounds != [false, false];
            if if o.is_sound() { heard } else { self.film.0 > 0 } {
                chip!(Spot::Out(*o), o.name());
            }
        }
        if !self.choice.out.is_sound() && self.choice.out != Out::Mov {
            x += self.u(18.0);
            chip!(Spot::Most(MOSTS[0]), tr("10 MB 以内", "Under 10 MB"));
            chip!(Spot::Most(MOSTS[1]), tr("25 MB 以内", "Under 25 MB"));
        }
        out
    }

    /// The buttons at the bottom.
    fn deeds(&self, f: &Fonts) -> Vec<(Spot, Icon, Rect, &'static str)> {
        let (w, h) = self.size;
        let (y, high) = (h - self.u(52.0), self.u(36.0));
        let mut out = Vec::new();
        let mut x = self.u(EDGE);
        let mut left = vec![(Spot::Delete, Icon::Trash, tr("删掉这段录像", "Delete this recording"))];
        if self.again {
            left.push((Spot::Again, Icon::Turn, tr("重录一次", "Record it again")));
        }
        for (s, i, t) in left {
            out.push((s, i, rect(x, y, high, high), t));
            x += high + self.u(6.0);
        }
        let text = self.save_text();
        let wide = f.width(text, 13.5 * self.scale) as i32 + self.u(36.0);
        let mut x = w - self.u(EDGE) - wide;
        out.push((Spot::Save, Icon::Check, rect(x, y, wide, high), text));
        for (s, i, t) in [
            (Spot::Copy, Icon::Copy, tr("复制，到聊天里直接粘贴", "Copy, to paste it into a chat")),
            (Spot::Drag, Icon::Through, tr("按住它，拖到别的软件里", "Hold it and drag it into another program")),
            (Spot::Share, Icon::Share, tr("分享", "Share")),
            (Spot::Folder, Icon::Folder, tr("打开所在的文件夹", "Show it in its folder")),
        ] {
            if s == Spot::Share && !self.can_share {
                continue;
            }
            x -= high + self.u(6.0);
            out.push((s, i, rect(x, y, high, high), t));
        }
        out
    }

    fn save_text(&self) -> &'static str {
        match (self.work, self.is_changed()) {
            (Some(_), _) => tr("停下", "Stop"),
            (_, true) => tr("存一份新的", "Save a new one"),
            _ => tr("就这样", "Keep it"),
        }
    }

    fn play_button(&self) -> Rect {
        rect(self.u(EDGE), self.line_y(), self.u(44.0), self.u(44.0))
    }

    fn close_button(&self) -> Rect {
        rect(self.size.0 - self.u(46.0), self.u(9.0), self.u(34.0), self.u(34.0))
    }

    fn at(&self, p: Point, f: &Fonts) -> Option<Spot> {
        if self.close_button().contains(p) {
            return Some(Spot::Close);
        }
        if let Some((s, ..)) = self.deeds(f).into_iter().find(|d| d.2.contains(p)) {
            return (self.work.is_none() || s == Spot::Save).then_some(s);
        }
        if self.work.is_some() {
            return None;
        }
        if let Some(r) = self.crop_box() {
            let n = self.u(12.0);
            if r.grow(n).contains(p) {
                let side = |v: i32, a: i32, b: i32| {
                    let n = n.min((b - a) / 3);
                    if v < a + n {
                        -1
                    } else if v >= b - n {
                        1
                    } else {
                        0
                    }
                };
                let s = (side(p.x, r.x, r.right()), side(p.y, r.y, r.bottom()));
                return Some(if s == (0, 0) { Spot::Inside } else { Spot::Side(s.0, s.1) });
            }
        }
        if self.play_button().contains(p) {
            return Some(Spot::Play);
        }
        let t = self.time_line();
        if t.grow(self.u(6.0)).contains(p) {
            let (a, b) = (self.x_of(self.choice.from), self.x_of(self.choice.to));
            let n = self.u(12.0);
            // The handles lie outside of what stays.
            return Some(if p.x < a + n / 3 && p.x > a - n {
                Spot::From
            } else if p.x > b - n / 3 && p.x < b + n {
                Spot::To
            } else {
                Spot::Time
            });
        }
        self.chips(f).into_iter().find(|c| c.1.contains(p)).and_then(|c| c.0)
    }

    pub fn cursor(&self) -> Cursor {
        match self.hover {
            Some(Spot::From | Spot::To) => Cursor::SizeWE,
            Some(Spot::Inside) => Cursor::Move,
            Some(Spot::Side(x, y)) => match x * y {
                1 => Cursor::SizeNWSE,
                -1 => Cursor::SizeNESW,
                _ if x != 0 => Cursor::SizeWE,
                _ => Cursor::SizeNS,
            },
            Some(_) => Cursor::Hand,
            None => Cursor::Arrow,
        }
    }

    // ---- what is pressed -------------------------------------------------------------------

    fn step(&mut self, by: i64) -> Option<Want> {
        let to = (self.now as i64 + by).clamp(self.choice.from as i64, self.choice.to as i64 - 1).max(0) as u64;
        (std::mem::replace(&mut self.now, to) != to).then_some(Want::Look)
    }

    /// Nothing shorter than this is left.
    const LEAST: u64 = 200;

    fn pull(&mut self, p: Point) -> Option<Want> {
        let at = self.time_at(p.x);
        match self.grab {
            Some(Grab::Time) => self.now = at.clamp(self.choice.from, self.choice.to.saturating_sub(1)),
            Some(Grab::From) => {
                // Close to the beginning or the end it snaps to them.
                let at = if p.x < self.time_line().x + self.u(4.0) { 0 } else { at };
                self.choice.from = at.min(self.choice.to.saturating_sub(Self::LEAST));
                self.now = self.choice.from;
            }
            Some(Grab::To) => {
                let at = if p.x > self.time_line().right() - self.u(4.0) { self.long } else { at };
                self.choice.to = at.max(self.choice.from + Self::LEAST).min(self.long);
                self.now = self.choice.to.saturating_sub(1);
            }
            Some(Grab::Loud(i, r)) => return self.turn(i, r, p),
            Some(Grab::Crop((x, y), from, old)) => {
                let (_, k) = self.screen();
                let d = pt(((p.x - from.x) as f32 / k) as i32, ((p.y - from.y) as f32 / k) as i32);
                let all = rect(0, 0, self.film.0, self.film.1);
                let r = if (x, y) == (0, 0) {
                    old.offset(d.x, d.y).clamp_into(&all)
                } else {
                    let least = 32.min(all.w).min(all.h);
                    let (mut l, mut t, mut r, mut b) = (old.x, old.y, old.right(), old.bottom());
                    match x {
                        -1 => l = (l + d.x).clamp(0, r - least),
                        1 => r = (r + d.x).clamp(l + least, all.w),
                        _ => {}
                    }
                    match y {
                        -1 => t = (t + d.y).clamp(0, b - least),
                        1 => b = (b + d.y).clamp(t + least, all.h),
                        _ => {}
                    }
                    Rect::from_edges(l, t, r, b)
                };
                // Films have even sizes.
                let r = rect(r.x & !1, r.y & !1, (r.right() & !1) - (r.x & !1), (r.bottom() & !1) - (r.y & !1));
                self.choice.crop = (r != all).then_some(r);
                return Some(Want::Repaint);
            }
            None => return None,
        }
        Some(Want::Look)
    }

    fn turn(&mut self, i: usize, r: Rect, p: Point) -> Option<Want> {
        let v = ((p.x - r.x) * 200 / r.w.max(1)).clamp(0, 200);
        // As it was is easy to find again.
        let v = if (v - 100).abs() < 9 { 100 } else { v as u32 };
        (std::mem::replace(&mut self.choice.loud[i], v) != v).then_some(Want::Repaint)
    }

    pub fn input(&mut self, i: &Input, f: &Fonts) -> Option<Want> {
        match i {
            Input::Move(p, _) => {
                if self.grab.is_some() {
                    return self.pull(*p);
                }
                let h = self.at(*p, f);
                if h == self.hover {
                    return None;
                }
                if h.is_some() {
                    // What was said about one thing gives way to what the next one is.
                    self.note.clear();
                }
                self.hover = h;
                Some(Want::Repaint)
            }
            Input::Down { at, button: Button::Left, .. } => {
                self.note.clear();
                self.hover = self.at(*at, f);
                match self.hover {
                    Some(s) => self.press(s, *at, f),
                    None if at.y < self.u(50.0) => Some(Want::Move),
                    None if self.stage().contains(*at) && self.work.is_none() && self.film.0 > 0 => self.press(Spot::Play, *at, f),
                    None => Some(Want::Repaint),
                }
            }
            Input::Up { at, .. } => {
                let held = self.grab.take();
                self.hover = self.at(*at, f);
                // The part that stays may have got another shape.
                held.map(|g| if matches!(g, Grab::From | Grab::To | Grab::Time) { Want::Look } else { Want::Repaint })
            }
            Input::Wheel { at, steps, .. } if self.time_line().contains(*at) && self.work.is_none() => self.step((-steps * 200.0) as i64),
            Input::Key(k, m) if self.work.is_none() => match k {
                Key::Esc if self.cropping => self.press(Spot::Crop, pt(0, 0), f),
                Key::Esc => Some(Want::Close),
                Key::Char('w') if m.ctrl => Some(Want::Close),
                Key::Char('c') if m.ctrl => Some(Want::Copy),
                Key::Char('s') if m.ctrl => Some(Want::Save),
                Key::Enter if self.cropping => self.press(Spot::Crop, pt(0, 0), f),
                Key::Enter => Some(Want::Save),
                Key::Space => self.press(Spot::Play, pt(0, 0), f),
                Key::Left => self.step(if m.shift { -1000 } else { -40 }),
                Key::Right => self.step(if m.shift { 1000 } else { 40 }),
                Key::Home => self.step(i64::MIN / 2),
                Key::End => self.step(i64::MAX / 2),
                // What lies before, or after this moment goes.
                Key::Char('i') => {
                    self.choice.from = self.now.min(self.choice.to.saturating_sub(Self::LEAST));
                    Some(Want::Repaint)
                }
                Key::Char('o') => {
                    self.choice.to = self.now.max(self.choice.from + Self::LEAST).min(self.long);
                    Some(Want::Repaint)
                }
                _ => None,
            },
            Input::Key(Key::Esc, _) => Some(Want::Stop),
            _ => None,
        }
    }

    fn press(&mut self, s: Spot, at: Point, f: &Fonts) -> Option<Want> {
        let c = &mut self.choice;
        Some(match s {
            Spot::Close => Want::Close,
            Spot::Play if self.playing => Want::Halt,
            Spot::Play => {
                if self.now + 60 >= c.to || self.now < c.from {
                    self.now = c.from;
                }
                Want::Play
            }
            Spot::Time | Spot::From | Spot::To => {
                self.grab = Some(match s {
                    Spot::Time => Grab::Time,
                    Spot::From => Grab::From,
                    _ => Grab::To,
                });
                return if s == Spot::Time { self.pull(at) } else { Some(Want::Repaint) };
            }
            Spot::Loud(i) => {
                let r = self.chips(f).into_iter().find(|c| c.0 == Some(s))?.1;
                self.grab = Some(Grab::Loud(i, r));
                self.turn(i, r, at);
                Want::Repaint
            }
            Spot::Side(x, y) => {
                let r = c.crop.unwrap_or(rect(0, 0, self.film.0, self.film.1));
                self.grab = Some(Grab::Crop((x, y), at, r));
                Want::Repaint
            }
            Spot::Inside => {
                let r = c.crop.unwrap_or(rect(0, 0, self.film.0, self.film.1));
                self.grab = Some(Grab::Crop((0, 0), at, r));
                Want::Repaint
            }
            Spot::Speed(v) => {
                c.speed = v;
                if self.playing { Want::Play } else { Want::Repaint }
            }
            Spot::Crop => {
                self.cropping = !self.cropping;
                Want::View
            }
            Spot::Uncrop => {
                c.crop = None;
                Want::View
            }
            Spot::Dress(d) => {
                c.dress = d;
                Want::View
            }
            Spot::Scale(v) => {
                c.scale = v;
                Want::Repaint
            }
            Spot::Out(o) => {
                let was = self.cropping;
                c.out = o;
                self.cropping &= !o.is_sound();
                if was != self.cropping || c.dress != Dress::Plain { Want::View } else { Want::Repaint }
            }
            Spot::Most(n) => {
                c.most = if c.most == n { 0 } else { n };
                Want::Repaint
            }
            Spot::Delete => Want::Delete,
            Spot::Again => Want::Again,
            Spot::Folder => Want::Folder,
            Spot::Share => Want::Share,
            Spot::Drag => Want::Drag,
            Spot::Copy => Want::Copy,
            Spot::Save if self.work.is_some() => Want::Stop,
            Spot::Save => Want::Save,
        })
    }

    // ---- what is seen ------------------------------------------------------------------------

    /// "0:03.2"
    fn moment(ms: u64) -> String {
        format!("{}:{:02}.{}", ms / 60_000, ms / 1000 % 60, ms / 100 % 10)
    }

    fn is_on(&self, s: Spot) -> bool {
        let c = &self.choice;
        match s {
            Spot::Speed(v) => c.speed == v,
            Spot::Crop => self.cropping,
            Spot::Dress(d) => c.dress == d,
            Spot::Scale(v) => c.scale == v,
            Spot::Out(o) => c.out == o,
            Spot::Most(n) => c.most == n,
            _ => false,
        }
    }

    pub fn paint(&self, c: &mut Canvas, f: &Fonts) {
        let t = theme();
        let s = self.scale;
        let o = pt(c.bounds.x, c.bounds.y);
        let all = c.bounds;
        c.fill_rect(all, t.panel);
        // What it is.
        let px = 14.5 * s;
        let mid = |y: i32, h: i32, px: f32| y + (h - f.metrics(px).1 as i32) / 2;
        let y = mid(o.y + self.u(8.0), self.u(36.0), px);
        let name = f.fit(&self.name, all.w as f32 * 0.55, px);
        let w = f.put(c, &name, (o.x + self.u(EDGE)) as f32, y, px, t.text);
        let mut about = Vec::new();
        if self.film.0 > 0 {
            about.push(format!("{} × {}", self.film.0, self.film.1));
        }
        if self.bytes > 0 {
            about.push(size(self.bytes));
        }
        f.put(c, &about.join("   "), (o.x + self.u(EDGE + 14.0)) as f32 + w, y + self.u(2.0), 12.5 * s, t.faint);
        let close = self.close_button().offset(o.x, o.y);
        if self.hover == Some(Spot::Close) {
            c.fill_rrect(close, 8.0 * s, t.hover);
        }
        icon(c, Icon::Close, close, self.u(18.0), t.faint);

        self.paint_picture(c, f, o);
        self.paint_time(c, f, o);
        for (spot, r, text) in self.chips(f) {
            let r = r.offset(o.x, o.y);
            let Some(spot) = spot else {
                f.put(c, text, r.x as f32, mid(r.y, r.h, 13.0 * s), 13.0 * s, t.faint);
                continue;
            };
            let hot = self.hover == Some(spot);
            if let Spot::Loud(i) = spot {
                let v = self.choice.loud[i] as i32;
                let (y, x) = (r.center().y, r.x + r.w * v / 200);
                let bar = rect(r.x, y - self.u(1.5), r.w, self.u(3.0));
                c.fill_rrect(bar, 1.5 * s, t.line);
                c.fill_rrect(Rect { w: x - r.x, ..bar }, 1.5 * s, t.accent);
                // Where it is as it was.
                c.fill_rect(rect(r.center().x, y - self.u(4.0), 1, self.u(8.0)), t.faint);
                c.circle(x as f32, y as f32, if hot { 7.0 } else { 6.0 } * s, t.accent);
                let text = if self.choice.out.is_mute() { "–".into() } else { format!("{v}%") };
                f.put(c, &text, (r.right() + self.u(10.0)) as f32, mid(r.y, r.h, 12.0 * s), 12.0 * s, t.faint);
                continue;
            }
            let on = self.is_on(spot);
            let back = match (on, hot) {
                (true, _) => t.soft_accent,
                (_, true) => t.line,
                _ => t.hover,
            };
            c.fill_rrect(r, 7.0 * s, back);
            f.put_centered(c, text, r, 13.0 * s, if on { t.accent } else { t.text });
        }
        self.paint_foot(c, f, o);
        c.frame(all, 1, mix(t.panel, t.text, 45));
    }

    fn paint_picture(&self, c: &mut Canvas, f: &Fonts, o: Point) {
        let t = theme();
        let s = self.scale;
        let stage = self.stage().offset(o.x, o.y);
        let bed = stage.grow(self.u(6.0));
        c.fill_rrect(bed, 8.0 * s, t.hover);
        if self.film.0 == 0 || self.choice.out.is_sound() {
            icon(c, Icon::Speaker, stage, self.u(64.0), t.faint);
            return;
        }
        let (pic, k) = self.screen();
        let pic = pic.offset(o.x, o.y);
        let Some(img) = &self.pic else { return };
        c.with_clip(bed, |c| {
            if (img.w, img.h) == (pic.w, pic.h) {
                c.blit(img, pt(pic.x, pic.y));
            } else {
                c.blit(&img.resized(pic.w, pic.h), pt(pic.x, pic.y));
            }
            if let Some(l) = self.dressed() {
                // Without see-through parts there is white in their place.
                let under = if self.choice.out.is_flat() { 0xFFFF_FFFF } else { t.hover };
                let tone = self.tone.unwrap_or(0xFF88_8888);
                l.paint(c, pic, s * k, tone, self.paper.as_deref(), &|c, r| c.fill_rect(r, under), f);
            }
        });
        if let Some(r) = self.crop_box() {
            let r = r.offset(o.x, o.y);
            let mut out = Vec::new();
            pic.subtract(&r, &mut out);
            out.into_iter().for_each(|d| c.fill_rect(d, 0x9000_0000));
            c.frame(r.grow(1), self.u(1.5).max(1), 0xFFFF_FFFF);
            for (x, y) in [(0, 0), (1, 0), (2, 0), (0, 1), (2, 1), (0, 2), (1, 2), (2, 2)] {
                let (x, y) = ((r.x + r.w * x / 2) as f32, (r.y + r.h * y / 2) as f32);
                c.circle(x, y, 5.5 * s, 0xFFFF_FFFF);
                c.circle(x, y, 4.0 * s, t.accent);
            }
            let text = self.choice.crop.map_or_else(|| tr("拖动边和角", "Pull the sides and corners").to_string(), |r| format!("{} × {}", r.w, r.h));
            let w = f.width(&text, 12.5 * s) as i32 + self.u(18.0);
            let b = rect(r.center().x - w / 2, r.center().y - self.u(13.0), w, self.u(26.0));
            c.fill_rrect(b, 7.0 * s, 0xB0000000);
            f.put_centered(c, &text, b, 12.5 * s, 0xFFFF_FFFF);
        }
    }

    fn paint_time(&self, c: &mut Canvas, f: &Fonts, o: Point) {
        let t = theme();
        let s = self.scale;
        let b = self.play_button().offset(o.x, o.y);
        c.fill_rrect(b, 10.0 * s, if self.hover == Some(Spot::Play) { t.line } else { t.hover });
        icon(c, if self.playing { Icon::Pause } else { Icon::Play }, b, self.u(22.0), t.text);
        let l = self.time_line().offset(o.x, o.y);
        c.fill_rrect(l, 6.0 * s, t.hover);
        if self.film.0 == 0 {
            icon(c, Icon::Speaker, l, self.u(20.0), t.faint);
        }
        let (w, _) = self.strip_size();
        c.with_clip(l, |c| {
            for (i, p) in self.strip.iter().enumerate() {
                if let Some(p) = p {
                    c.blit(p, pt(l.x + l.w * i as i32 / STRIP as i32, l.y));
                }
            }
            let _ = w;
        });
        let (a, z) = (self.x_of(self.choice.from) + o.x, self.x_of(self.choice.to) + o.x);
        // What goes is faint.
        c.fill_rect(Rect::from_edges(l.x, l.y, a, l.bottom()), with_alpha(t.panel, 190));
        c.fill_rect(Rect::from_edges(z, l.y, l.right(), l.bottom()), with_alpha(t.panel, 190));
        let n = self.u(9.0);
        let edge = self.u(2.5);
        c.fill_rect(Rect::from_edges(a, l.y - edge, z, l.y), t.accent);
        c.fill_rect(Rect::from_edges(a, l.bottom(), z, l.bottom() + edge), t.accent);
        for (x, spot) in [(a - n, Spot::From), (z, Spot::To)] {
            let r = Rect::from_edges(x, l.y - edge, x + n, l.bottom() + edge);
            c.fill_rrect(r, 3.0 * s, if self.hover == Some(spot) { mix(t.accent, t.text, 50) } else { t.accent });
            c.fill_rect(rect(r.center().x, r.center().y - self.u(7.0), self.u(1.5).max(1), self.u(14.0)), t.on_accent);
        }
        let x = self.x_of(self.now) + o.x;
        c.fill_rect(Rect::from_edges(x - self.u(2.0), l.y - self.u(5.0), x + self.u(2.0), l.bottom() + self.u(5.0)), 0xFFFF_FFFF);
        c.fill_rect(Rect::from_edges(x - self.u(1.0), l.y - self.u(5.0), x + self.u(1.0), l.bottom() + self.u(5.0)), t.text);
        let x = (l.right() + self.u(22.0)) as f32;
        f.put(c, &Self::moment(self.now.saturating_sub(self.choice.from)), x, l.y + self.u(1.0), 15.0 * s, t.text);
        let long = format!("{} {}", tr("共", "of"), Self::moment(self.new_long()));
        f.put(c, &long, x, l.y + self.u(23.0), 12.5 * s, t.faint);
    }

    fn paint_foot(&self, c: &mut Canvas, f: &Fonts, o: Point) {
        let t = theme();
        let s = self.scale;
        let deeds = self.deeds(f);
        let mut tip = None;
        for (spot, ic, r, text) in &deeds {
            let r = r.offset(o.x, o.y);
            let hot = self.hover == Some(*spot);
            if *spot == Spot::Save {
                let back = if self.work.is_some() { RED } else { t.accent };
                c.fill_rrect(r, 9.0 * s, if hot { mix(back, t.text, 30) } else { back });
                f.put_centered(c, text, r, 13.5 * s, if self.work.is_some() { 0xFFFF_FFFF } else { t.on_accent });
                continue;
            }
            if hot {
                c.fill_rrect(r, 8.0 * s, t.hover);
                tip = Some(*text);
            }
            let ink = match spot {
                _ if self.work.is_some() => t.line,
                Spot::Delete => RED,
                _ => t.text,
            };
            icon(c, *ic, r, self.u(19.0), ink);
        }
        // Between the two groups: how far it is, what something does, or what happened.
        let left = deeds.iter().filter(|d| matches!(d.0, Spot::Delete | Spot::Again)).map(|d| d.2.right()).max().unwrap_or(0);
        let right = deeds.iter().filter(|d| !matches!(d.0, Spot::Delete | Spot::Again)).map(|d| d.2.x).min().unwrap_or(0);
        let y = o.y + self.size.1 - self.u(52.0);
        let room = Rect::from_edges(o.x + left + self.u(18.0), y, o.x + right - self.u(18.0), y + self.u(36.0));
        let px = 13.0 * s;
        let top = room.y + (room.h - f.metrics(px).1 as i32) / 2;
        if let Some((n, bytes)) = self.work {
            let mut text = format!("{} {n}%", tr("正在做", "Making it"));
            if bytes > 0 {
                text += &format!("{}{}", tr("，大约 ", ", about "), size(bytes));
            }
            let w = f.put(c, &text, room.x as f32, top, px, t.text) as i32 + self.u(14.0);
            let bar = Rect::from_edges(room.x + w, room.center().y - self.u(3.0), room.right(), room.center().y + self.u(3.0));
            c.fill_rrect(bar, 3.0 * s, t.hover);
            c.fill_rrect(Rect { w: bar.w * n.min(100) as i32 / 100, ..bar }, 3.0 * s, t.accent);
            return;
        }
        let about = match self.hover {
            Some(Spot::Out(o)) => Some(o.about()),
            Some(Spot::Most(_)) => Some(tr("太大就自动缩小画面、降一点画质", "Gets smaller and a little less sharp until it fits")),
            Some(Spot::From | Spot::To) => Some(tr("拖动，剪掉头尾", "Pull to cut off the beginning or the end")),
            Some(Spot::Dress(Dress::Clear | Dress::Back)) => Some(tr("和截图的美化用同一套设置", "With the same settings as for screenshots")),
            _ => tip,
        };
        let (text, ink) = match about {
            Some(t2) if self.note.is_empty() => (t2, t.faint),
            _ => (self.note.as_str(), t.accent),
        };
        f.put(c, &f.fit(text, room.w as f32, px), room.x as f32, top, px, ink);
    }
}

impl View for Cutter {
    fn stops(&self, f: &Fonts) -> Vec<Stop> {
        let mut v = vec![Stop::new(Kind::Text, rect(self.u(EDGE), self.u(8.0), self.size.0 / 2, self.u(36.0)), &self.name)];
        let busy = self.work.is_some();
        let play = if self.playing { tr("暂停", "Pause") } else { tr("播放", "Play") };
        v.push(Stop::new(Kind::Button, self.play_button(), play).off(busy));
        let c = &self.choice;
        let left = format!("{} {} – {}", Self::moment(self.now), Self::moment(c.from), Self::moment(c.to));
        let help = tr("左右方向键挪动，I 剪掉前面，O 剪掉后面", "Arrows move it; I cuts what lies before, O what lies after");
        v.push(Stop::new(Kind::Slider, self.time_line(), tr("时间轴", "Timeline")).value(left).help(help).off(busy));
        // Each row begins with the word for what it is about.
        let mut group = "";
        for (spot, r, text) in self.chips(f) {
            let Some(s) = spot else {
                group = text;
                continue;
            };
            let on = self.is_on(s);
            v.push(
                match s {
                    Spot::Loud(i) => {
                        let at = self.choice.loud[i];
                        Stop { track: Some((r.x, r.right(), at as f32 / 200.0)), ..Stop::new(Kind::Slider, r, group).value(format!("{at}%")) }
                    }
                    Spot::Crop | Spot::Uncrop => Stop::new(Kind::Button, r, text),
                    _ => Stop::new(Kind::Choice, r, format!("{group}{}{text}", tr("：", ": "))).on(on),
                }
                .off(busy),
            );
        }
        if !self.note.is_empty() {
            v.push(Stop::new(Kind::Text, rect(self.u(EDGE), self.size.1 - self.u(52.0), self.size.0 / 2, self.u(36.0)), &self.note));
        }
        v.extend(self.deeds(f).into_iter().map(|(s, _, r, text)| Stop::new(Kind::Button, r, text).off(busy && s != Spot::Save)));
        v.push(Stop::new(Kind::Button, self.close_button(), tr("关闭", "Close")));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Mods;

    fn some() -> Cutter {
        let mut c = Cutter::new(1.0, (960, 680), "录屏 1.mp4".into(), (1280, 720), 10_000, [true, true], false);
        c.can = OUTS.to_vec();
        c.can_share = true;
        c.again = true;
        c.bytes = 3_400_000;
        c
    }

    #[test]
    fn choices_cross_over() {
        let mut c = Choice::new(5000, Out::Apng);
        c.crop = Some(rect(10, 20, 300, 200));
        (c.from, c.speed, c.loud, c.scale, c.most, c.dress) = (1200, 150, [30, 200], 50, 25, Dress::Clear);
        assert_eq!(Choice::from_line(&c.to_line()), Some(c));
        assert_eq!(Choice::from_line("gif 1 2"), None);
    }

    #[test]
    fn cutting_by_hand() {
        let f = Fonts::new([]);
        let m = Mods::default();
        let mut c = some();
        let down = |at| Input::Down { at, button: Button::Left, clicks: 1, mods: m };
        let up = |at| Input::Up { at, button: Button::Left, mods: m };
        let t = c.time_line();
        // The front handle, a quarter of the way in.
        c.input(&Input::Move(pt(t.x - 3, t.center().y), m), &f);
        assert_eq!(c.hover, Some(Spot::From));
        c.input(&down(pt(t.x - 3, t.center().y)), &f);
        c.input(&Input::Move(pt(t.x + t.w / 4, t.y), m), &f);
        c.input(&up(pt(t.x + t.w / 4, t.y)), &f);
        assert!(c.choice.from.abs_diff(2500) < 20 && c.now == c.choice.from && c.is_changed());
        // And back: it snaps to the beginning.
        c.input(&down(pt(t.x + t.w / 4 - 5, t.y)), &f);
        c.input(&Input::Move(pt(0, t.y), m), &f);
        c.input(&up(pt(0, t.y)), &f);
        assert!(!c.is_changed());
        // A part of the picture.
        assert_eq!(c.press(Spot::Crop, pt(0, 0), &f), Some(Want::View));
        let b = c.crop_box().unwrap();
        c.input(&down(pt(b.x, b.y)), &f);
        assert_eq!(c.hover, Some(Spot::Side(-1, -1)));
        c.input(&Input::Move(pt(b.x + b.w / 2, b.y + b.h / 2), m), &f);
        c.input(&up(pt(b.x + b.w / 2, b.y + b.h / 2)), &f);
        let r = c.choice.crop.unwrap();
        assert!((r.x - 640).abs() < 6 && (r.y - 360).abs() < 6 && r.right() == 1280 && r.bottom() == 720, "{r:?}");
        c.press(Spot::Crop, pt(0, 0), &f);
        let (size, part) = c.view();
        assert_eq!(part, r);
        assert!((size.0 * 9 - size.1 * 16).abs() < 40);
        // Everything that can be pressed has a place of its own, inside the window.
        let all: Vec<Rect> = c.chips(&f).iter().map(|c| c.1).chain(c.deeds(&f).iter().map(|d| d.2)).collect();
        for (i, a) in all.iter().enumerate() {
            assert!(a.right() <= 960 && a.bottom() <= 680, "{a:?}");
            assert!(all[i + 1..].iter().all(|b| b.intersect(a).is_empty()));
        }
    }
}
