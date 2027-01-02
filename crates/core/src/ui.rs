//! Look and feel shared by every window: colours, icons, strings.

use crate::canvas::{Canvas, Color, Mask, Path, mix, with_alpha};
use crate::geom::Rect;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Display;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

/// A language of the interface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Zh,
    /// Chinese as Taiwan writes it.
    Hant,
    Ja,
    En,
}

impl Lang {
    pub const ALL: [Lang; 4] = [Lang::Zh, Lang::Hant, Lang::Ja, Lang::En];

    pub fn code(self) -> &'static str {
        ["zh", "zh-Hant", "ja", "en"][self as usize]
    }

    /// As it calls itself.
    pub fn name(self) -> &'static str {
        ["简体中文", "繁體中文", "日本語", "English"][self as usize]
    }

    /// From how a system or a file names it, such as zh_TW.UTF-8.
    pub fn read(s: &str) -> Option<Lang> {
        let s = s.to_ascii_lowercase().replace('_', "-");
        let full = ["hant", "-tw", "-hk", "-mo"].iter().any(|w| s.contains(w)) && !s.contains("hans");
        match s.get(..2)? {
            "zh" if full => Some(Lang::Hant),
            "zh" => Some(Lang::Zh),
            "ja" => Some(Lang::Ja),
            "en" => Some(Lang::En),
            _ => None,
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);
static COLOURS: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
static STRONG: AtomicBool = AtomicBool::new(false);
static STILL: AtomicBool = AtomicBool::new(false);

pub fn set_lang(l: Lang) {
    LANG.store(l as u8, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    Lang::ALL[LANG.load(Ordering::Relaxed) as usize]
}

/// How the system is set up to look: for the taste of its user, and for eyes that need it.
#[derive(Clone, Copy, Default, Debug)]
pub struct Taste {
    pub dark: bool,
    /// Strong contrast is wanted; where the system has colours of its own for that, these.
    pub strong: bool,
    pub colours: Option<Theme>,
    /// Nothing is to move that need not.
    pub still: bool,
}

pub fn set_taste(t: Taste) {
    let c = t.colours.filter(|_| t.strong).unwrap_or(Theme::of(t.dark, t.strong));
    let all = [c.panel, c.text, c.faint, c.hover, c.line, c.accent, c.on_accent, c.soft_accent];
    COLOURS.iter().zip(all).for_each(|(a, c)| a.store(c, Ordering::Relaxed));
    STRONG.store(t.strong, Ordering::Relaxed);
    STILL.store(t.still, Ordering::Relaxed);
}

pub fn still() -> bool {
    STILL.load(Ordering::Relaxed)
}

/// Chinese and English live side by side in the code. Traditional Chinese is turned out of the
/// simplified, and Japanese lies in lang/ja.tsv.
pub fn tr(zh: &'static str, en: &'static str) -> &'static str {
    tr_in(lang(), zh, en)
}

pub fn tr_in(l: Lang, zh: &'static str, en: &'static str) -> &'static str {
    match l {
        Lang::Zh => zh,
        Lang::Hant => full(zh),
        Lang::Ja => japanese(zh, en).unwrap_or(en),
        Lang::En => en,
    }
}

/// Puts what it is given where {0}, {1} and so on stand.
pub fn fill(text: &str, with: &[&dyn Display]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        out += before;
        let n = after.split_once('}').and_then(|(n, rest)| Some((with.get(n.parse::<usize>().ok()?)?, rest)));
        if let Some((w, r)) = n {
            out += &w.to_string();
            rest = r;
        } else {
            out.push('{');
            rest = after;
        }
    }
    out + rest
}

fn full(zh: &'static str) -> &'static str {
    static DONE: Mutex<Vec<(usize, &'static str)>> = Mutex::new(Vec::new());
    let Ok(mut done) = DONE.lock() else { return zh };
    // A text stands where it stands for as long as the program runs.
    let at = zh.as_ptr() as usize ^ zh.len() << 48;
    match done.binary_search_by_key(&at, |d| d.0) {
        Ok(i) => done[i].1,
        Err(i) => {
            let new = Box::leak(crate::talk::hans::shown(zh).into_boxed_str());
            done.insert(i, (at, new));
            new
        }
    }
}

include!("key.rs");
include!(concat!(env!("OUT_DIR"), "/ja.rs"));

fn japanese(zh: &str, en: &str) -> Option<&'static str> {
    let i = JA.binary_search_by_key(&ja_key(zh, en), |j| j.0).ok()?;
    let from = JA[i].1 as usize;
    JA_TEXT.get(from..from + JA[i].2 as usize)
}

/// Key names as this desktop writes them.
pub const CTRL: &str = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" };

/// On a Mac the F keys belong to the system.
pub const PIN: &str = if cfg!(target_os = "macos") { "⌘T" } else { "F3" };

pub const ACCENT: Color = 0xFF00A389;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Theme {
    pub panel: Color,
    pub text: Color,
    pub faint: Color,
    pub hover: Color,
    pub line: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub soft_accent: Color,
}

impl Theme {
    pub const fn of(dark: bool, strong: bool) -> Theme {
        match (dark, strong) {
            (false, false) => Theme {
                panel: 0xFFFFFFFF,
                text: 0xFF25292E,
                faint: 0xFF7A8087,
                hover: 0xFFF0F2F4,
                line: 0xFFE3E6E9,
                accent: ACCENT,
                on_accent: 0xFFFFFFFF,
                soft_accent: 0xFFD9F3EE,
            },
            (true, false) => Theme {
                panel: 0xFF24272B,
                text: 0xFFE8EAED,
                faint: 0xFF9AA0A6,
                hover: 0xFF34383D,
                line: 0xFF3A3E44,
                accent: 0xFF2CC4A8,
                on_accent: 0xFF06231E,
                soft_accent: 0xFF1F4740,
            },
            (false, true) => Theme {
                panel: 0xFFFFFFFF,
                text: 0xFF000000,
                faint: 0xFF33383D,
                hover: 0xFFDDE1E5,
                line: 0xFF000000,
                accent: 0xFF00594A,
                on_accent: 0xFFFFFFFF,
                soft_accent: 0xFFC9F2EA,
            },
            (true, true) => Theme {
                panel: 0xFF000000,
                text: 0xFFFFFFFF,
                faint: 0xFFDADDE0,
                hover: 0xFF333333,
                line: 0xFFFFFFFF,
                accent: 0xFF5CF5D9,
                on_accent: 0xFF000000,
                soft_accent: 0xFF00382F,
            },
        }
    }
}

pub fn theme() -> Theme {
    let c = |n: usize| COLOURS[n].load(Ordering::Relaxed);
    if c(0) == 0 {
        // Nobody has said yet.
        return Theme::of(false, false);
    }
    Theme { panel: c(0), text: c(1), faint: c(2), hover: c(3), line: c(4), accent: c(5), on_accent: c(6), soft_accent: c(7) }
}

/// The line around a panel, which is hardly to be seen unless somebody needs it.
fn edge(t: &Theme) -> Color {
    match STRONG.load(Ordering::Relaxed) {
        true => t.line,
        false if crate::image::luma(t.panel) > 128 => 0x1E000000,
        false => 0x2EFFFFFF,
    }
}

/// The line around a window.
pub fn rim(t: &Theme) -> Color {
    if STRONG.load(Ordering::Relaxed) { t.line } else { mix(t.panel, t.text, 45) }
}

/// Annotation colours, tuned to stay readable on light and dark pictures.
pub const SWATCHES: [Color; 8] = [0xFFEF3340, 0xFFFF8A00, 0xFFFFC917, 0xFF1DB954, 0xFF1E88FF, 0xFF8B46FF, 0xFF1F2328, 0xFFFFFFFF];

pub fn swatch_name(n: usize) -> &'static str {
    match n {
        0 => tr("红", "Red"),
        1 => tr("橙", "Orange"),
        2 => tr("黄", "Yellow"),
        3 => tr("绿", "Green"),
        4 => tr("蓝", "Blue"),
        5 => tr("紫", "Purple"),
        6 => tr("黑", "Black"),
        _ => tr("白", "White"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Icon {
    Rect,
    Ellipse,
    Arrow,
    Line,
    Pen,
    Marker,
    Text,
    Number,
    Mosaic,
    Spotlight,
    Undo,
    Redo,
    Scroll,
    Ocr,
    Pin,
    Save,
    Close,
    Check,
    Copy,
    Trash,
    Dropper,
    Sliders,
    Filled,
    Outline,
    Blur,
    Solid,
    Brush,
    Boxed,
    TextPlain,
    TextOutline,
    TextFilled,
    Backdrop,
    Folder,
    Play,
    Stop,
    Camera,
    Power,
    Clock,
    Link,
    Turn,
    Flip,
    Actual,
    Through,
    Glass,
    Curve,
    Snap,
    Shield,
    Round,
    Desktop,
    Picture,
    Shaped,
    Seen,
    History,
    Search,
    Share,
    Window,
    More,
    Film,
    Record,
    Pause,
    Speaker,
    Mic,
    Webcam,
    Click,
    Keys,
    Translate,
    Again,
    Edit,
}

impl Icon {
    /// 24 x 24 drawing. Letters: M/L/C/Q/Z as in SVG, `o` circle, `r` rounded
    /// box, `f` filled box.
    const fn art(self) -> &'static str {
        match self {
            Icon::Translate => {
                "M 3 6 L 12.6 6 M 7.8 3.4 L 7.8 6 M 10.8 6 Q 9.2 11 3.4 13.8 M 4.8 6 Q 6.6 10.8 11 12.9 \
M 11.4 20.6 L 16 9.8 L 20.6 20.6 M 13.1 16.9 L 18.9 16.9"
            }
            Icon::Again => {
                "M 19.4 12 C 19.4 7.9 16.1 4.6 12 4.6 C 9.2 4.6 6.8 6.1 5.5 8.4 M 5.2 4.6 L 5.2 8.8 L 9.4 8.8 M 4.6 12 C 4.6 16.1 7.9 19.4 12 19.4 C 14.8 19.4 17.2 17.9 18.5 15.6 M 18.8 19.4 L 18.8 15.2 L 14.6 15.2"
            }
            Icon::Edit => "M 4.6 19.4 L 5.4 15.4 L 15.6 5.2 L 18.8 8.4 L 8.6 18.6 Z M 13.4 7.4 L 16.6 10.6",
            Icon::Rect => "r 3.8 5.3 16.4 13.4 2.2",
            Icon::Ellipse => "o 12 12 8.2",
            Icon::Arrow => "M 5.5 18.5 L 18 6 M 9.5 5.8 L 18.2 5.8 L 18.2 14.5",
            Icon::Line => "M 5 19 L 19 5",
            Icon::Pen => "M 4.3 19.7 L 5.4 15.3 L 15.9 4.8 C 16.9 3.8 18.3 3.8 19.2 4.8 C 20.2 5.7 20.2 7.1 19.2 8.1 L 8.7 18.6 Z M 14 6.7 L 17.3 10",
            Icon::Marker => "M 9 13 L 16 4.5 L 20.3 8 L 13.3 16.5 L 9.8 16.8 Z M 9 13 L 9.8 16.8 L 7.4 18.6 L 5 16.6 Z M 4 21 L 20 21",
            Icon::Text => "M 5 7.5 L 5 5 L 19 5 L 19 7.5 M 12 5 L 12 19 M 9.3 19 L 14.7 19",
            Icon::Number => "o 12 12 8.4 M 10.3 9.6 L 12.5 8 L 12.5 16",
            Icon::Mosaic => "r 3.8 3.8 16.4 16.4 2.4 f 4.6 4.6 4.9 4.9 f 14.5 4.6 4.9 4.9 f 9.5 9.5 5 5 f 4.6 14.5 4.9 4.9 f 14.5 14.5 4.9 4.9",
            Icon::Spotlight => {
                "M 3.8 8 L 3.8 6 Q 3.8 3.8 6 3.8 L 8 3.8 M 16 3.8 L 18 3.8 Q 20.2 3.8 20.2 6 L 20.2 8 M 20.2 16 L 20.2 18 Q 20.2 20.2 18 20.2 L 16 20.2 M 8 20.2 L 6 20.2 Q 3.8 20.2 3.8 18 L 3.8 16 f 8 8.5 8 7"
            }
            Icon::Undo => "M 8 5 L 4 9 L 8 13 M 4.4 9 L 14 9 C 17.6 9 20 11.2 20 14 C 20 16.8 17.6 19 14 19 L 9.5 19",
            Icon::Redo => "M 16 5 L 20 9 L 16 13 M 19.6 9 L 10 9 C 6.4 9 4 11.2 4 14 C 4 16.8 6.4 19 10 19 L 14.5 19",
            Icon::Scroll => {
                "M 5.5 9.5 L 5.5 5.7 Q 5.5 3.5 7.7 3.5 L 16.3 3.5 Q 18.5 3.5 18.5 5.7 L 18.5 9.5 M 12 8 L 12 20.5 M 7.8 16.4 L 12 20.6 L 16.2 16.4"
            }
            Icon::Ocr => {
                "M 3.8 8 L 3.8 6 Q 3.8 3.8 6 3.8 L 8 3.8 M 16 3.8 L 18 3.8 Q 20.2 3.8 20.2 6 L 20.2 8 M 20.2 16 L 20.2 18 Q 20.2 20.2 18 20.2 L 16 20.2 M 8 20.2 L 6 20.2 Q 3.8 20.2 3.8 18 L 3.8 16 M 8.3 8.5 L 15.7 8.5 M 12 8.5 L 12 16"
            }
            Icon::Pin => {
                "M 8.8 3.8 L 15.2 3.8 M 10 3.8 L 10 9.4 C 8 10.4 6.6 12 6.6 14.3 L 17.4 14.3 C 17.4 12 16 10.4 14 9.4 L 14 3.8 M 12 14.3 L 12 20.5"
            }
            Icon::Save => {
                "M 12 3.8 L 12 15 M 7.6 10.8 L 12 15.2 L 16.4 10.8 M 4.2 15.5 L 4.2 18 Q 4.2 20.2 6.4 20.2 L 17.6 20.2 Q 19.8 20.2 19.8 18 L 19.8 15.5"
            }
            Icon::Close => "M 6 6 L 18 18 M 18 6 L 6 18",
            Icon::Check => "M 4.5 12.8 L 9.6 17.8 L 19.5 6.8",
            Icon::Copy => "r 8.6 8.6 11.6 11.6 2.3 M 6 15.4 Q 3.8 15.4 3.8 13.2 L 3.8 6 Q 3.8 3.8 6 3.8 L 13.2 3.8 Q 15.4 3.8 15.4 6",
            Icon::Trash => {
                "M 4.5 6.6 L 19.5 6.6 M 9 6.6 L 9 4.2 L 15 4.2 L 15 6.6 M 6.4 6.6 L 7.3 19.8 L 16.7 19.8 L 17.6 6.6 M 10.2 10.3 L 10.5 16.2 M 13.8 10.3 L 13.5 16.2"
            }
            Icon::Dropper => {
                "M 12.5 6.5 L 17.5 11.5 M 14.8 8.8 L 17.3 6.2 C 17.9 5.4 18.9 5.2 19.3 5.6 M 13.5 7.8 L 5.6 15.7 L 4.6 19.4 L 8.3 18.4 L 16.2 10.5 M 16 7.4 L 18.3 5 C 19 4.3 20 5.2 19.3 6 L 17 8.4"
            }
            Icon::Sliders => "M 4 7.5 L 12.8 7.5 M 17.2 7.5 L 20 7.5 o 15 7.5 2.2 M 4 16.5 L 6.8 16.5 M 11.2 16.5 L 20 16.5 o 9 16.5 2.2",
            Icon::Filled => "r 4 5.5 16 13 2 f 4.5 6 15 12",
            Icon::Outline => "r 4 5.5 16 13 2",
            Icon::Blur => {
                "M 12 3.8 C 15.5 8 18 11 18 14.3 C 18 17.7 15.3 20.2 12 20.2 C 8.7 20.2 6 17.7 6 14.3 C 6 11 8.5 8 12 3.8 Z M 12 17 C 13.8 17 14.9 15.9 14.9 14.3"
            }
            Icon::Solid => "f 4 5.5 16 13",
            Icon::Brush => "M 4.5 15 C 7 7 10 20 13 12 C 14.5 8 17 8 19.5 9.5",
            Icon::Boxed => {
                "M 4 8 L 4 5.5 L 7 5.5 M 10.5 5.5 L 13.5 5.5 M 17 5.5 L 20 5.5 L 20 8 M 20 11 L 20 13 M 20 16 L 20 18.5 L 17 18.5 M 13.5 18.5 L 10.5 18.5 M 7 18.5 L 4 18.5 L 4 16 M 4 13 L 4 11"
            }
            Icon::TextPlain => "M 6 19 L 12 5 L 18 19 M 8.2 14 L 15.8 14",
            Icon::TextOutline => "r 3.5 3.5 17 17 3 M 7.8 17 L 12 7 L 16.2 17 M 9.3 13.6 L 14.7 13.6",
            Icon::TextFilled => "r 3.5 3.5 17 17 3 f 4 4 16 16 x M 7.8 17 L 12 7 L 16.2 17 M 9.3 13.6 L 14.7 13.6",
            Icon::Backdrop => "r 3.8 3.8 16.4 16.4 3.4 f 7.6 8.4 8.8 7.2",
            Icon::Folder => {
                "M 3.8 7.5 Q 3.8 5.5 5.8 5.5 L 9.5 5.5 L 11.5 8 L 18.2 8 Q 20.2 8 20.2 10 L 20.2 16.5 Q 20.2 18.5 18.2 18.5 L 5.8 18.5 Q 3.8 18.5 3.8 16.5 Z"
            }
            Icon::Play => "M 8 5.5 L 18.5 12 L 8 18.5 Z",
            Icon::Stop => "r 6.5 6.5 11 11 1.5",
            Icon::Camera => {
                "M 3.8 9 Q 3.8 7 5.8 7 L 8 7 L 9.5 4.8 L 14.5 4.8 L 16 7 L 18.2 7 Q 20.2 7 20.2 9 L 20.2 17 Q 20.2 19 18.2 19 L 5.8 19 Q 3.8 19 3.8 17 Z o 12 12.8 3.4"
            }
            Icon::Power => "M 12 3.8 L 12 11 M 7.2 6.6 C 3.6 9.4 3.4 14.6 6.3 17.6 C 9.4 20.8 14.6 20.8 17.7 17.6 C 20.6 14.6 20.4 9.4 16.8 6.6",
            Icon::Clock => "o 12 12 8.2 M 12 7.2 L 12 12 L 15.4 14",
            Icon::Turn => {
                "M 19.4 9.2 C 18.2 6 15.3 4 12 4 C 7.6 4 4 7.6 4 12 C 4 16.4 7.6 20 12 20 C 15.4 20 18.3 17.9 19.5 14.9 M 19.8 4.4 L 19.8 9.4 L 14.8 9.4"
            }
            Icon::Flip => {
                "M 12 3.6 L 12 6 M 12 9 L 12 11 M 12 13 L 12 15 M 12 18 L 12 20.4 M 8.6 6 L 8.6 18 L 3.4 18 Z M 15.4 6 L 15.4 18 L 20.6 18 Z"
            }
            Icon::Actual => "M 4.6 8.2 L 7 6.4 L 7 17.6 M 15.6 8.2 L 18 6.4 L 18 17.6 M 11.9 9.9 L 12.1 9.9 M 11.9 14.6 L 12.1 14.6",
            Icon::Through => "M 9.4 9.4 L 20.2 13.2 L 15.4 15.4 L 13.2 20.2 Z M 4 8.6 L 4 4 L 8.6 4 M 12.4 4 L 15 4 M 4 12.4 L 4 15",
            Icon::Glass => "o 10.5 10.5 6.3 M 15.2 15.2 L 20 20 M 10.5 7.8 L 10.5 13.2 M 7.8 10.5 L 13.2 10.5",
            Icon::Curve => "M 4.5 17.5 C 5.5 9.5 11 7 18.4 8.6 M 13.6 4.6 L 18.8 8.7 L 14.3 13.6",
            Icon::Snap => "M 4 6.5 L 4 17.5 M 20 6.5 L 20 17.5 M 7.5 12 L 16.5 12 M 7.5 8 L 7.5 16 M 16.5 8 L 16.5 16",
            Icon::Shield => {
                "M 12 3.6 L 19 6.2 L 19 11.6 C 19 15.9 16.2 18.9 12 20.4 C 7.8 18.9 5 15.9 5 11.6 L 5 6.2 Z M 8.8 11.9 L 11.2 14.3 L 15.4 9.8"
            }
            Icon::Round => {
                "M 4.2 19.8 L 4.2 11.2 C 4.2 7.3 7.3 4.2 11.2 4.2 L 19.8 4.2 M 19.8 8.4 L 19.8 10.4 M 19.8 14 L 19.8 16 M 8.2 19.8 L 10.2 19.8 M 14 19.8 L 16 19.8"
            }
            Icon::Desktop => "r 3.6 4.6 16.8 11.6 2 M 12 16.2 L 12 19.6 M 8.2 19.8 L 15.8 19.8",
            Icon::Picture => "r 3.8 4.8 16.4 14.4 2.4 o 9 9.9 1.5 M 4.6 16.6 L 9.4 13.2 L 12.4 15.4 L 16 11.6 L 19.8 15",
            Icon::Shaped => "M 4.5 6 L 19.5 6 M 4.5 10 L 19.5 10 M 4.5 14 L 19.5 14 M 4.5 18 L 12.5 18",
            Icon::Seen => "M 4.5 6 L 13.5 6 M 8.5 10 L 19.5 10 M 8.5 14 L 15.5 14 M 4.5 18 L 10.5 18",
            Icon::History => {
                "M 4.6 9 C 5.8 6 8.7 4 12 4 C 16.4 4 20 7.6 20 12 C 20 16.4 16.4 20 12 20 C 8.6 20 5.7 17.9 4.5 14.9 M 4.2 4.4 L 4.2 9.4 L 9.2 9.4 M 12 7.8 L 12 12.2 L 15.2 14"
            }
            Icon::Search => "o 10.8 10.8 6.2 M 15.4 15.4 L 20 20",
            Icon::Share => {
                "M 12 14.5 L 12 3.8 M 7.8 7.8 L 12 3.6 L 16.2 7.8 M 8 10.6 L 6.2 10.6 Q 4.6 10.6 4.6 12.2 L 4.6 18.6 Q 4.6 20.2 6.2 20.2 L 17.8 20.2 Q 19.4 20.2 19.4 18.6 L 19.4 12.2 Q 19.4 10.6 17.8 10.6 L 16 10.6"
            }
            Icon::Window => "r 3.8 4.8 16.4 14.4 2.2 M 4 9 L 20 9",
            Icon::Film => "r 3.6 6.4 11.6 11.2 2.4 M 15.2 10.6 L 20.4 7.6 L 20.4 16.4 L 15.2 13.4",
            Icon::Record => "o 12 12 8.2 f 9 9 6 6",
            Icon::Pause => "M 8.6 6 L 8.6 18 M 15.4 6 L 15.4 18",
            Icon::Speaker => {
                "M 4 9.4 L 7.4 9.4 L 12 5.4 L 12 18.6 L 7.4 14.6 L 4 14.6 Z M 15 9.2 C 16.5 10.8 16.5 13.2 15 14.8 M 17.6 6.8 C 20.6 9.8 20.6 14.2 17.6 17.2"
            }
            Icon::Mic => "r 9 3.8 6 10.6 3 M 5.6 11.6 C 5.6 15.2 8.4 17.6 12 17.6 C 15.6 17.6 18.4 15.2 18.4 11.6 M 12 17.6 L 12 20.6",
            Icon::Webcam => "o 12 10.6 6.8 o 12 10.6 2.6 M 7 20.4 L 17 20.4",
            Icon::Click => {
                "M 11 11 L 20.2 14.4 L 15.8 16 L 14.2 20.4 Z M 9.4 4 L 9.4 6.4 M 4 9.4 L 6.4 9.4 M 5.6 5.6 L 7.2 7.2 M 13.2 5.6 L 11.8 7.2 M 5.6 13.2 L 7.2 11.8"
            }
            Icon::Keys => "r 3.4 6.4 17.2 11.2 2.2 M 7 10 L 7.2 10 M 10.3 10 L 10.5 10 M 13.5 10 L 13.7 10 M 16.8 10 L 17 10 M 8 14.2 L 16 14.2",
            Icon::More => "o 6 12 0.9 o 12 12 0.9 o 18 12 0.9",
            Icon::Link => {
                "M 10 14 C 8.5 12.5 8.5 10.5 10 9 L 13 6 C 14.5 4.5 17 4.5 18.3 5.8 C 19.6 7.1 19.6 9.5 18.1 11 L 16.5 12.6 M 14 10 C 15.5 11.5 15.5 13.5 14 15 L 11 18 C 9.5 19.5 7 19.5 5.7 18.2 C 4.4 16.9 4.4 14.5 5.9 13 L 7.5 11.4"
            }
        }
    }
}

thread_local! {
    static ICONS: RefCell<HashMap<(Icon, u32), Rc<Mask>>> = RefCell::default();
}

/// Icon as coverage, `size` pixels square.
pub fn icon_mask(icon: Icon, size: i32) -> Rc<Mask> {
    ICONS.with_borrow_mut(|c| c.entry((icon, size as u32)).or_insert_with(|| Rc::new(render_icon(icon.art(), size))).clone())
}

fn render_icon(art: &str, size: i32) -> Mask {
    let k = size as f32 / 24.0;
    let half = (0.85 * k).max(0.6);
    let mut m = Mask::new(crate::geom::rect(0, 0, size, size).grow(2));
    let mut fills: Vec<(Path, bool)> = Vec::new();
    let mut it = art.split_ascii_whitespace().peekable();
    let (mut cur, mut start) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
    let mut lines: Vec<[f32; 4]> = Vec::new();
    while let Some(cmd) = it.next() {
        let mut n = || it.next().and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0) * k;
        match cmd {
            "M" => {
                cur = (n(), n());
                start = cur;
            }
            "L" => {
                let p = (n(), n());
                lines.push([cur.0, cur.1, p.0, p.1]);
                cur = p;
            }
            "C" | "Q" => {
                let (a, b) = ((n(), n()), (n(), n()));
                let (c1, c2, end) = if cmd == "C" {
                    (a, b, (n(), n()))
                } else {
                    let m = |p: (f32, f32)| (p.0 + (a.0 - p.0) * 2.0 / 3.0, p.1 + (a.1 - p.1) * 2.0 / 3.0);
                    (m(cur), m(b), b)
                };
                let p0 = cur;
                for i in 1..=10 {
                    let t = i as f32 / 10.0;
                    let u = 1.0 - t;
                    let f = |a: f32, b: f32, c: f32, d: f32| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d;
                    let p = (f(p0.0, c1.0, c2.0, end.0), f(p0.1, c1.1, c2.1, end.1));
                    lines.push([cur.0, cur.1, p.0, p.1]);
                    cur = p;
                }
            }
            "Z" => lines.push([cur.0, cur.1, start.0, start.1]),
            "o" => {
                let (x, y, r) = (n(), n(), n());
                let mut p = Path::new();
                p.ellipse(x, y, r + half, r + half, false);
                p.ellipse(x, y, r - half, r - half, true);
                fills.push((p, false));
            }
            "r" => {
                let (x, y, w, h, r) = (n(), n(), n(), n(), n());
                let mut p = Path::new();
                p.rrect(x - half, y - half, x + w + half, y + h + half, r + half, false);
                p.rrect(x + half, y + half, x + w - half, y + h - half, (r - half).max(0.0), true);
                fills.push((p, false));
            }
            "f" => {
                let (x, y, w, h) = (n(), n(), n(), n());
                let mut p = Path::new();
                p.rrect(x, y, x + w, y + h, 0.8 * k, false);
                fills.push((p, false));
            }
            // What follows is cut out of what came before.
            "x" => fills.push((Path::new(), true)),
            _ => {}
        }
    }
    let cut = fills.iter().any(|f| f.1);
    for (p, _) in &fills {
        let b = m.r;
        p.fill(b, &mut |y, x0, x1, c| {
            let i = ((y - b.y) * b.w - b.x) as usize;
            for a in &mut m.a[i + x0 as usize..i + x1 as usize] {
                *a = (*a).max(c);
            }
        });
    }
    let mut strokes = Mask::new(m.r);
    for l in lines {
        strokes.capsule(l[0], l[1], l[2], l[3], half);
    }
    let inside = m.r;
    for y in inside.y..inside.bottom() {
        for x in inside.x..inside.right() {
            let s = strokes.row(y)[(x - strokes.r.x) as usize];
            let a = &mut m.a[((y - inside.y) * inside.w + x - inside.x) as usize];
            *a = if cut { (*a).min(255 - s) } else { (*a).max(s) };
        }
    }
    m
}

pub fn icon(c: &mut Canvas, icon: Icon, r: Rect, size: i32, color: Color) {
    let m = icon_mask(icon, size);
    c.mask(&m, r.x + (r.w - size) / 2, r.y + (r.h - size) / 2, color);
}

/// Floating surface: shadow, body, hairline.
pub fn panel(c: &mut Canvas, r: Rect, rad: f32, s: f32) {
    let t = theme();
    c.shadow(r, rad, 14.0 * s, (4.0 * s) as i32, 90);
    c.fill_rrect(r, rad, t.panel);
    c.stroke_rrect(r, rad, 1.0, edge(&t));
}

/// Room the shadow of `panel` needs around it.
pub fn panel_bounds(r: Rect, s: f32) -> Rect {
    r.grow((20.0 * s) as i32)
}

/// Black or white, whichever reads better on `c`.
pub fn contrast(c: Color) -> Color {
    if crate::image::luma(c) > 165 { 0xFF1F2328 } else { 0xFFFFFFFF }
}

pub fn lighten(c: Color, t: u32) -> Color {
    mix(c, 0xFFFFFFFF, t)
}

pub fn ghost(c: Color, a: u32) -> Color {
    with_alpha(c, a)
}
