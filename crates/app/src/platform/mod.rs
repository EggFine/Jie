//! What Jie needs from a desktop, and the desktops that provide it.

use jie_core::canvas::Canvas;
use jie_core::config::Hotkey;
use jie_core::editor::Shot;
use jie_core::geom::{Point, Rect};
use jie_core::image::Image;
use jie_core::input::{Cursor, Input, WinInfo};
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
mod dbus;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(target_os = "linux")]
mod tray;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(windows)]
pub mod win;
#[cfg(target_os = "linux")]
mod wire;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
mod xkb;

pub type Result<T> = jie_core::codec::Result<T>;
pub type WinId = u32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// Covers one whole monitor, above everything, takes the keyboard.
    Overlay,
    /// Floats above other windows; never takes the keyboard by itself.
    Pin,
    /// Small tool window above others that must not take focus.
    Panel,
    /// Popup that closes when something else is clicked; takes the keyboard.
    Menu,
    /// Ordinary window (settings); takes the keyboard.
    Window,
    /// Coloured strip that lets clicks through.
    Mark,
}

/// The screen at one moment.
pub struct Capture {
    pub shots: Vec<Shot>,
    pub wins: Vec<WinInfo>,
    pub pointer: Point,
}

#[derive(Debug)]
pub enum Event {
    Input(WinId, Input),
    /// A key with the Super/Windows/Control key held, for recording shortcuts.
    MetaKey(WinId, jie_core::input::Key, jie_core::input::Mods),
    /// The window lost the keyboard or was asked to close.
    Leave(WinId),
    Timer(u32),
    Hotkey(u32),
    /// Tray icon clicked: main button, or the menu one, at a position.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Tray(bool, Point),
    /// A command line handed over by a second copy of the program.
    Command(Vec<String>),
    /// Something worth a look later (worker thread finished).
    Wake,
}

pub type Paint<'a> = &'a mut dyn FnMut(&mut Canvas);

pub trait Backend {
    fn capture(&mut self) -> Result<Capture>;
    /// Current pixels of an area, for long screenshots.
    fn grab(&mut self, r: Rect) -> Result<Image>;
    /// Monitor under `p`: its area without panels, and the interface scale.
    fn screen_at(&mut self, p: Point) -> (Rect, f32);
    fn pointer(&mut self) -> Point;

    fn open(&mut self, role: Role, r: Rect) -> Result<WinId>;
    fn close(&mut self, id: WinId);
    fn place(&mut self, id: WinId, r: Rect);
    /// Repaint areas of a window. The canvas is in desktop coordinates.
    fn paint(&mut self, id: WinId, areas: &[Rect], f: Paint);
    fn cursor(&mut self, id: WinId, c: Cursor);
    /// Turn text input on at this caret position, or off.
    fn text_input(&mut self, id: WinId, caret: Option<Rect>);
    fn opacity(&mut self, id: WinId, a: f32);
    fn click_through(&mut self, id: WinId, on: bool);
    /// Start moving the window with the pointer, if the system does that itself.
    fn drag(&mut self, _id: WinId) -> bool {
        false
    }
    fn warp(&mut self, p: Point);

    fn copy_image(&mut self, img: &Image) -> Result<()>;
    fn copy_text(&mut self, s: &str) -> Result<()>;
    fn paste_text(&mut self) -> Option<String>;
    fn paste_image(&mut self) -> Option<Image>;

    /// Turn the wheel over `at`; positive scrolls down. False if not allowed.
    fn scroll(&mut self, at: Point, steps: i32) -> bool;
    fn can_scroll(&mut self) -> bool;

    /// Whether the screen can be watched and small windows put beside it, which a long
    /// screenshot needs.
    fn can_watch(&mut self) -> bool {
        true
    }
    /// Say something through the desktop, where Jie cannot place a small window itself.
    fn notify(&mut self, _words: &str) -> bool {
        false
    }

    fn ask_path(&mut self, suggested: &Path) -> Option<PathBuf>;
    fn ask_folder(&mut self, now: &Path) -> Option<PathBuf>;
    fn open_link(&mut self, url: &str);

    /// Replace all global shortcuts; tells which could not be had.
    fn hotkeys(&mut self, keys: &[(u32, Hotkey)]) -> Vec<u32>;
    /// The desktop keeps the keyboard to itself: shortcuts are set up in its own settings.
    fn desktop_has_keys(&self) -> bool {
        false
    }
    fn tray(&mut self, on: bool);
    fn autostart(&mut self, on: bool) -> Result<()>;
    fn after(&mut self, ms: u32, token: u32);
    /// Lets another thread wake the event loop.
    fn waker(&self) -> Box<dyn Fn() + Send>;
    /// Nothing is open any more: give unused memory back.
    fn rest(&mut self) {}
    fn quit(&mut self);
}

/// Add a recognised word; no space between Chinese characters.
fn glue(t: &mut String, word: &str) {
    let wide = |c: Option<char>| c.is_some_and(|c| c as u32 >= 0x2E80);
    if !t.is_empty() && !(wide(t.chars().last()) && wide(word.chars().next())) {
        t.push(' ');
    }
    t.push_str(word);
}

/// Cut a tall picture where nothing is written, for recognisers with a size limit.
/// Returns each part with its distance from the top.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn slices(img: &Image, max: i32) -> Vec<(i32, Image)> {
    let max = max.max(64);
    let mut out = Vec::new();
    let mut y = 0;
    while y < img.h {
        let end = y + max;
        let cut = if end >= img.h {
            img.h
        } else {
            // The calmest row in the last quarter.
            let noise = |y: &i32| img.row(*y).windows(2).filter(|p| p[0] != p[1]).count();
            (end - max / 4..end).rev().min_by_key(noise).unwrap_or(end).max(y + 1)
        };
        out.push((y, img.crop(Rect { x: 0, y, w: img.w, h: cut - y })));
        y = cut;
    }
    out
}

#[cfg(debug_assertions)]
static ZOOM: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// How much to enlarge a picture of this width for a recogniser that takes `max` at most.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn zoom(w: i32, max: i32) -> i32 {
    #[cfg(debug_assertions)]
    if let k @ 1.. = ZOOM.load(std::sync::atomic::Ordering::Relaxed) {
        return k;
    }
    if w * 2 <= max { 2 } else { 1 }
}

/// Recognise text. Runs on a worker thread.
pub fn read_text(img: &Image) -> Result<Vec<(Rect, String)>> {
    #[cfg(debug_assertions)]
    if std::env::var_os("JIE_OCR_TRY").is_some() && ZOOM.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        for (k, grey) in [(1, false), (2, false), (2, true), (3, false), (3, true), (4, false), (4, true)] {
            ZOOM.store(k, std::sync::atomic::Ordering::Relaxed);
            let mut i = img.clone();
            if grey {
                for p in &mut i.px {
                    let [b, g, r, _] = p.to_le_bytes().map(u32::from);
                    *p = 0xFF00_0000 | (((r * 77 + g * 150 + b * 29) >> 8) * 0x10101);
                }
            }
            let t = std::time::Instant::now();
            let found = read_text(&i).unwrap_or_default();
            eprintln!("OCR x{k} grey {grey} {} ms, {} rows", t.elapsed().as_millis(), found.len());
            found.iter().take(6).for_each(|l| eprintln!("OCR     {}", l.1));
        }
        ZOOM.store(0, std::sync::atomic::Ordering::Relaxed);
    }
    #[cfg(target_os = "linux")]
    let found = linux::read_text(img);
    #[cfg(windows)]
    let found = win::ocr::read_text(img);
    #[cfg(target_os = "macos")]
    let found = mac::ocr::read_text(img);
    found.map(in_rows)
}

/// Recognisers hand out one visual row in several pieces: put them together again.
fn in_rows(mut pieces: Vec<(Rect, String)>) -> Vec<(Rect, String)> {
    pieces.sort_by_key(|l| l.0.center().y);
    let mut rows: Vec<Vec<(Rect, String)>> = Vec::new();
    for (r, t) in pieces {
        match rows.last_mut() {
            Some(row) if (row[0].0.center().y - r.center().y).abs() < row[0].0.h.min(r.h) / 2 => row.push((r, t)),
            _ => rows.push(vec![(r, t)]),
        }
    }
    let mut out: Vec<(Rect, String)> = Vec::new();
    for mut row in rows {
        row.sort_by_key(|l| l.0.x);
        let first = out.len();
        for (r, t) in row {
            match out.get_mut(first..).and_then(|o| o.last_mut()) {
                Some((b, s)) if r.x - b.right() < r.h.max(b.h) * 3 => {
                    *b = b.union(&r);
                    glue(s, &t);
                }
                _ => out.push((r, t)),
            }
        }
    }
    // Icons and lines read as stray dashes.
    out.retain(|l| l.1.chars().any(char::is_alphanumeric));
    out
}

/// Hand a command to a Jie that is already running.
pub fn send_to_running(args: &[String]) -> bool {
    #[cfg(target_os = "linux")]
    return linux::send_to_running(args);
    #[cfg(windows)]
    return win::send_to_running(args);
    #[cfg(target_os = "macos")]
    return mac::send_to_running(args);
}

pub fn run(ask: crate::app::Ask, resident: bool) -> Result<()> {
    #[cfg(target_os = "linux")]
    return linux::run(ask, resident);
    #[cfg(windows)]
    return win::run(ask, resident);
    #[cfg(target_os = "macos")]
    return mac::run(ask, resident);
}
