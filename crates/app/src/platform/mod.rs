//! What Jie needs from a desktop, and the desktops that provide it.

use jie_core::canvas::Canvas;
use jie_core::config::Hotkey;
use jie_core::editor::Shot;
use jie_core::formats::Format;
use jie_core::geom::{Point, Rect};
use jie_core::image::Image;
use jie_core::input::{Cursor, Input, Key, Mods, WinInfo};
use jie_core::stops::Stop;
use jie_core::words::{Row, in_rows};
use jie_film::cut::{Pack, Play, Rate, Show};
use jie_film::make;
use jie_film::mp4::Track;
use jie_film::take::Press;
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
mod atspi;
#[cfg(target_os = "linux")]
mod beside;
#[cfg(target_os = "linux")]
mod cast;
#[cfg(unix)]
mod curl;
#[cfg(target_os = "linux")]
mod dbus;
#[cfg(target_os = "linux")]
mod evdev;
#[cfg(target_os = "linux")]
mod ffmpeg;
#[cfg(target_os = "linux")]
mod letters;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(target_os = "macos")]
mod mac_reader;
mod told;
#[cfg(target_os = "linux")]
mod tray;
#[cfg(target_os = "linux")]
mod v4l;
pub mod vault;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(windows)]
pub mod win;
#[cfg(windows)]
mod win_net;
#[cfg(windows)]
mod win_uia;
#[cfg(target_os = "linux")]
mod wire;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
mod xkb;

#[cfg(target_os = "linux")]
pub use linux::film;
#[cfg(target_os = "macos")]
pub use mac::film;
#[cfg(windows)]
pub use win::film;

#[cfg(unix)]
pub use curl::fetch;
#[cfg(windows)]
pub use win_net::fetch;

/// The translator that the system brings along.
#[cfg(target_os = "macos")]
pub use mac::{has_own_words, own_words};
#[cfg(not(target_os = "macos"))]
pub fn has_own_words() -> bool {
    false
}

#[cfg(test)]
mod film_tests;

#[cfg(target_os = "linux")]
pub use linux::fonts;
#[cfg(target_os = "macos")]
pub use mac::fonts;
#[cfg(windows)]
pub use win::fonts;

/// What the system lends to those who cut films.
pub struct Lent;

impl make::Kit for Lent {
    fn show(&self, t: &Track) -> Result<Box<dyn Show>> {
        film::show(t)
    }
    fn pack(&self, size: (usize, usize), fps: u32, hevc: bool, rate: Rate) -> Result<Box<dyn Pack>> {
        film::pack(size, fps, hevc, rate)
    }
    #[cfg(target_os = "macos")]
    fn clear(&self, size: (usize, usize), fps: u32, rate: Rate) -> Result<Box<dyn Pack>> {
        film::clear(size, fps, rate)
    }
    fn play(&self, _: &Track) -> Result<Box<dyn Play>> {
        film::play()
    }
    fn press(&self) -> Result<Box<dyn Press>> {
        film::press_known()
    }
}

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
    /// See-through where nothing is painted, below the panels. Lets clicks through until
    /// told not to.
    Ghost,
    /// The finished picture in a corner: above others, without taking the keyboard. Where
    /// Jie may not choose the place, an ordinary small window.
    Corner,
}

/// What a screenshot leaves out.
#[derive(Clone, Copy, Default, Debug)]
pub struct Skip {
    /// The icons on the desktop.
    pub icons: bool,
    /// Jie's own windows, pins above all.
    pub own: bool,
    /// Not left out: what is brighter than white. No Linux desktop tells it.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub bright: bool,
}

/// What to record.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Spec {
    /// None for sound alone. Even numbers of pixels.
    pub area: Option<Rect>,
    pub fps: u32,
    pub pointer: bool,
    /// What the computer plays, and the microphone.
    pub system: bool,
    pub mic: bool,
    /// The newer codec: smaller files, understood by fewer programs.
    pub hevc: bool,
    /// Windows that are left out, where the recorder has to do that.
    pub without: Vec<u32>,
}

/// Mouse and keyboard as they are right now, in whatever program.
#[derive(Default, Debug)]
pub struct Held {
    /// None where only the desktop knows; whoever records may hear it from there.
    pub at: Option<Point>,
    /// The main button, and any other.
    pub main: bool,
    pub other: bool,
    pub mods: Mods,
    pub meta: bool,
    /// Keys that are down, without the modifiers.
    pub keys: Vec<Key>,
}

pub trait Hands {
    fn look(&mut self) -> Held;
    /// Whether what is typed goes into a field for passwords. None where nobody can tell.
    fn secret(&mut self) -> Option<bool> {
        None
    }
}

/// A camera that is on.
pub trait Lens {
    /// Wait for its next picture.
    fn look(&mut self) -> Result<Image>;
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
    /// A screen reader goes to what is in a window under this number, or presses it.
    Reach(WinId, usize, bool),
    /// It moves a slider there.
    Slide(WinId, usize, f32),
    /// Something worth a look later (worker thread finished).
    Wake,
}

/// A window as screen readers are told of it. Places are those on the desktop.
#[derive(Clone, PartialEq)]
pub struct Spoken {
    pub win: WinId,
    pub title: &'static str,
    pub r: Rect,
    pub stops: Vec<Stop>,
    /// What the keys go to.
    pub focus: Option<usize>,
}

pub type Paint<'a> = &'a mut dyn FnMut(&mut Canvas);

pub trait Backend {
    fn capture(&mut self, skip: Skip) -> Result<Capture>;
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
    /// Give the keyboard to a panel, or back to whoever had it.
    fn focus(&mut self, id: WinId, on: bool);
    fn opacity(&mut self, id: WinId, a: f32);
    fn click_through(&mut self, id: WinId, on: bool);
    /// Start moving the window with the pointer, if the system does that itself.
    fn drag(&mut self, _id: WinId) -> bool {
        false
    }
    fn warp(&mut self, p: Point);
    /// Where a window is by now that a capture listed, while it can be seen.
    fn window(&mut self, _id: u64) -> Option<Rect> {
        None
    }
    /// Keep a window of ours out of recordings. False where that cannot be.
    fn leave_out(&mut self, _id: WinId) -> bool {
        false
    }

    fn copy_image(&mut self, img: &Image) -> Result<()>;
    fn copy_text(&mut self, s: &str) -> Result<()>;
    /// A file, as file managers copy them.
    fn copy_file(&mut self, f: &Path) -> Result<()>;
    fn paste_text(&mut self) -> Option<String>;
    fn paste_image(&mut self) -> Option<Image>;

    /// Turn the wheel over `at`; positive scrolls down, or right if `sideways`. False if
    /// not allowed.
    fn scroll(&mut self, at: Point, steps: i32, sideways: bool) -> bool;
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
    /// Choose a picture file.
    fn ask_picture(&mut self) -> Option<PathBuf>;
    fn open_link(&mut self, url: &str);
    /// Show a file or folder the way the system does.
    fn open_file(&mut self, f: &Path);

    /// Let the pointer, which is pressed on this window, carry a file into another program.
    /// Returns once it is let go, and whether somebody took it.
    fn drag_out(&mut self, id: WinId, f: &Path, small: &Image) -> bool;
    /// Hand a file to another program of the user's choice.
    fn share(&mut self, id: WinId, f: &Path);
    fn can_share(&self) -> bool {
        true
    }
    /// File with the picture behind the desktop.
    fn wallpaper(&mut self) -> Option<PathBuf>;

    /// Replace all global shortcuts; tells which could not be had.
    fn hotkeys(&mut self, keys: &[(u32, Hotkey)]) -> Vec<u32>;
    /// The desktop keeps the keyboard to itself: shortcuts are set up in its own settings.
    fn desktop_has_keys(&self) -> bool {
        false
    }
    fn tray(&mut self, on: bool);
    /// Show in the tray for how long something is recorded; and whether the last while is kept.
    fn filming(&mut self, clock: Option<&str>, keeps: bool);
    fn autostart(&mut self, on: bool) -> Result<()>;
    /// Take the Print Screen key from the system's own tool, where that needs a setting.
    fn print_key(&mut self, _on: bool) -> Result<()> {
        Ok(())
    }
    /// Menus of the file manager, "open with", and `jie://` addresses.
    fn file_menu(&mut self, _on: bool) -> Result<()> {
        Ok(())
    }
    /// The system has yet to let Jie see the screen.
    fn locked(&self) -> bool {
        false
    }
    /// Take the user to where that is allowed.
    fn unlock(&mut self) {}
    fn after(&mut self, ms: u32, token: u32);
    /// Lets another thread wake the event loop.
    fn waker(&self) -> Box<dyn Fn() + Send>;
    /// Whether a screen reader wants to know what is in the windows.
    fn reader(&mut self) -> bool {
        false
    }
    /// What is in them by now.
    fn describe(&mut self, _all: Vec<Spoken>) {}
    /// Say this now.
    fn announce(&mut self, _words: &str) {}
    /// Nothing is open any more: give unused memory back.
    fn rest(&mut self) {}
    fn quit(&mut self);
}

/// Free bytes on the disk that has this folder.
pub fn room(folder: &Path) -> Option<u64> {
    #[cfg(unix)]
    unsafe {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
        let mut s: libc::statvfs = std::mem::zeroed();
        // Their width differs from system to system.
        #[allow(clippy::unnecessary_cast)]
        (libc::statvfs(name.as_ptr(), &mut s) == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
    }
    #[cfg(windows)]
    unsafe {
        let name: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(folder.as_os_str()).chain([0]).collect();
        let mut free = 0;
        let name = windows::core::PCWSTR(name.as_ptr());
        windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(name, Some(&mut free), None, None).ok()?;
        Some(free)
    }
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

/// Recognise text, here and now. The recognisers of Windows and macOS keep what they
/// loaded for as long as the program runs, so there a second process does it.
pub fn read_text(img: &Image) -> Result<Vec<Row>> {
    #[cfg(target_os = "linux")]
    use linux::read_text as read;
    #[cfg(target_os = "macos")]
    use mac::ocr::read_text as read;
    #[cfg(windows)]
    use win::ocr::read_text as read;

    // Recognisers are made for scanned paper, and screen text is small: enlarging helps.
    let fits = |k: &i32| img.w * k <= 8000 && (img.w * k) as i64 * (img.h * k) as i64 <= 24_000_000;
    let most = |k: i32| (1..=k).rev().find(fits).unwrap_or(1);
    #[cfg(target_os = "macos")]
    {
        // Chinese is read well only when it is asked for first, and everything else only when
        // it is not. Small letters are easily overlooked, but not the same ones at another
        // size.
        let rows = read(img, most(2), false)?;
        let mut tall: Vec<i32> = rows.iter().map(|l| l.r.h).collect();
        jie_core::order(&mut tall, |h| *h as i64);
        let small = tall.get(tall.len() / 2).is_none_or(|h| *h < 18);
        let more = read(img, most(if small { 3 } else { 2 }), true)?;
        Ok(in_rows(jie_core::words::best_of(rows, more)))
    }
    #[cfg(target_os = "linux")]
    {
        // Made for letters of about this height.
        let k = jie_core::words::usual_height(img).map_or(2, |h| (42 + h / 2) / h).clamp(1, 4);
        #[cfg(debug_assertions)]
        eprintln!("letters {:?}, {k} times", jie_core::words::usual_height(img));
        read(img, most(k)).map(in_rows)
    }
    #[cfg(windows)]
    {
        // This one is quick and choosy: a first look tells how small the text is.
        let first = read(img, 1)?;
        let mut tall: Vec<i32> = first.iter().map(|l| l.r.h).collect();
        jie_core::order(&mut tall, |h| *h as i64);
        let k = most(tall.get(tall.len() / 2).map_or(2, |h| (50 + h / 2) / h.max(&1)).clamp(1, 4));
        Ok(in_rows(if k == 1 { first } else { read(img, k)? }))
    }
}

/// A picture file of any kind the system knows, whatever its name says.
pub fn decode(f: &Path) -> Result<Image> {
    #[cfg(target_os = "linux")]
    return linux::decode(f);
    #[cfg(target_os = "macos")]
    return mac::files::decode(f);
    #[cfg(windows)]
    return win::files::decode(f);
}

/// HEIC and AVIF, where the system writes them.
/// `glow`: how much brighter than white it is, for where the system can keep that.
pub fn encode(img: &Image, glow: Option<&Image>, f: Format) -> Result<Vec<u8>> {
    #[cfg(not(target_os = "macos"))]
    let _ = glow;
    #[cfg(target_os = "linux")]
    return linux::encode(img, f);
    #[cfg(target_os = "macos")]
    return mac::files::encode(img, glow, f);
    #[cfg(windows)]
    return win::files::encode(img, f);
}

/// Whether the system tells how much brighter than white a screen is.
pub fn lamps() -> bool {
    #[cfg(target_os = "macos")]
    return mac::lamps();
    // Tried on Linux to see what the settings look like then.
    #[cfg(not(target_os = "macos"))]
    return cfg!(windows) || cfg!(debug_assertions) && std::env::var_os("JIE_LAMP").is_some();
}

/// Which of those two there are.
pub fn can_encode() -> Vec<Format> {
    #[cfg(target_os = "linux")]
    return linux::can_encode();
    #[cfg(target_os = "macos")]
    return mac::files::can_encode();
    #[cfg(windows)]
    return win::files::can_encode();
}

/// What people call the program behind a window, from what a capture tells.
pub fn app_name(raw: &str) -> String {
    #[cfg(windows)]
    return win::app_name(raw);
    #[cfg(not(windows))]
    raw.into()
}

/// What to do about it when the recogniser does not know the letters that the user reads.
pub fn lacks_letters() -> Option<String> {
    if jie_core::ui::lang() == jie_core::ui::Lang::En {
        return None;
    }
    #[cfg(target_os = "linux")]
    return linux::lacks().map(|l| jie_core::ui::fill(jie_core::ui::tr("要认中文，还得装 tesseract 的中文包（{0}）", ""), &[&l]));
    #[cfg(windows)]
    return (!win::ocr::is_for_reader()).then(|| jie_core::ui::tr("系统里没有中文识别，可在 Windows 设置的“语言”里添加", "").into());
    #[cfg(target_os = "macos")]
    None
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
