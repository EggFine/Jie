//! Windows: plain Win32 windows drawn from memory, and the system's own text recognition.

use super::{Backend, Capture, Event, Paint, Result, Role, Skip, WinId};
use crate::app::{App, Ask};
use jie_core::canvas::{Canvas, Mask};
use jie_core::codec::{Effort, decode_dib, decode_png, encode_dib, encode_png};
use jie_core::config::Hotkey;
use jie_core::editor::Shot;
use jie_core::formats::{FORMATS, Format};
use jie_core::geom::{Point, Rect, pt, rect};
use jie_core::image::Image;
use jie_core::input::{Button, Cursor, Input, Key, Mods, WinInfo};
use jie_core::text::{Fonts, System};
use jie_core::ui::{Lang, Taste, Theme, tr};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Console::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT, OleInitialize};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Controls::{Dialogs, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR, w};

#[path = "win_files.rs"]
pub mod files;
#[path = "win_film.rs"]
pub mod film;
#[path = "win_lens.rs"]
mod lens;

const CLASS: PCWSTR = w!("JieWindow");
const HELPER: PCWSTR = w!("JieHelper");
const RUNNING: PCWSTR = w!("Jie is running");
const WM_TRAY: u32 = WM_APP + 1;
const WM_WAKE: u32 = WM_APP + 2;
/// Timer that watches for clicks beside an open menu; other timers are tokens plus one.
const WATCH: usize = 0xFFFF;
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

// ---- what the system prefers ------------------------------------------------------

/// A windowed program starts without a console: borrow the one it was typed into.
pub fn attach_console() {
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        if out.is_err() || out.is_ok_and(|h| h.0.is_null()) {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

pub fn time_of(ms: u64) -> [i32; 6] {
    use windows::Win32::System::Time::*;
    // Counted from 1601, in tenths of a microsecond.
    let t = ms * 10_000 + 116_444_736_000_000_000;
    let (mut world, mut here) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = FileTimeToSystemTime(&FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 }, &mut world);
        let _ = SystemTimeToTzSpecificLocalTime(None, &world, &mut here);
    }
    [here.wYear, here.wMonth, here.wDay, here.wHour, here.wMinute, here.wSecond].map(i32::from)
}

pub fn language() -> String {
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    // The low ten bits name the language, the others the region: Taiwan, Hong Kong and Macao.
    match id & 0x3FF {
        0x04 if matches!(id, 0x0404 | 0x0C04 | 0x1404 | 0x7C04) => "zh-Hant",
        0x04 => "zh",
        0x11 => "ja",
        _ => "en",
    }
    .into()
}

pub fn taste() -> Taste {
    let mut high = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    let mut moves: BOOL = true.into();
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETHIGHCONTRAST, high.cbSize, Some((&raw mut high).cast()), Default::default());
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut moves).cast()), Default::default());
    }
    let strong = high.dwFlags.contains(HCF_HIGHCONTRASTON);
    // The colours that the user has chosen for this.
    let of = |n: SYS_COLOR_INDEX| {
        let c = unsafe { GetSysColor(n) };
        0xFF00_0000 | (c & 0xFF) << 16 | c & 0xFF00 | c >> 16 & 0xFF
    };
    let colours = strong.then(|| Theme {
        panel: of(COLOR_WINDOW),
        text: of(COLOR_WINDOWTEXT),
        faint: of(COLOR_WINDOWTEXT),
        hover: jie_core::canvas::mix(of(COLOR_WINDOW), of(COLOR_WINDOWTEXT), 50),
        line: of(COLOR_WINDOWTEXT),
        accent: of(COLOR_HIGHLIGHT),
        on_accent: of(COLOR_HIGHLIGHTTEXT),
        soft_accent: jie_core::canvas::mix(of(COLOR_WINDOW), of(COLOR_HIGHLIGHT), 70),
    });
    Taste { dark: is_dark(), strong, colours, still: !moves.as_bool() }
}

fn is_dark() -> bool {
    let (mut v, mut n) = (1u32, 4u32);
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut v).cast()),
            Some(&mut n),
        )
    };
    r.is_ok() && v == 0
}

/// Map a file instead of reading it: fonts are large and little of them is used.
fn map_file(p: &Path) -> Option<&'static [u8]> {
    unsafe {
        let f = CreateFileW(&HSTRING::from(p.as_os_str()), GENERIC_READ.0, FILE_SHARE_READ, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None).ok()?;
        let mut size = 0i64;
        let map = GetFileSizeEx(f, &mut size).ok().and_then(|_| CreateFileMappingW(f, None, PAGE_READONLY, 0, 0, PCWSTR::null()).ok());
        let _ = CloseHandle(f);
        let map = map?;
        let at = MapViewOfFile(map, FILE_MAP_READ, 0, 0, 0).Value;
        let _ = CloseHandle(map);
        (!at.is_null()).then(|| std::slice::from_raw_parts(at.cast::<u8>(), size as usize))
    }
}

pub fn fonts() -> Fonts {
    let dir = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
    let lang = jie_core::ui::lang();
    let (latin, han) = ([("segoeui.ttf", 0), ("tahoma.ttf", 0)], [("msyh.ttc", 1), ("simhei.ttf", 0), ("simsun.ttc", 0)]);
    let own: &[(&str, u32)] = match lang {
        Lang::Hant => &[("msjh.ttc", 1), ("mingliu.ttc", 1)],
        Lang::Ja => &[("YuGothM.ttc", 1), ("meiryo.ttc", 2), ("msgothic.ttc", 1)],
        _ => &[],
    };
    let mut list: Vec<(&str, u32)> = Vec::new();
    let pick = |names: &[(&'static str, u32)], list: &mut Vec<(&str, u32)>| {
        list.extend(names.iter().find(|n| dir.join(n.0).exists()));
    };
    pick(own, &mut list);
    if language().starts_with("zh") && lang != Lang::En {
        pick(&han, &mut list);
        pick(&latin, &mut list);
    } else {
        pick(&latin, &mut list);
        pick(&han, &mut list);
    }
    list.extend([("seguiemj.ttf", 0), ("YuGothM.ttc", 1), ("malgun.ttf", 0), ("seguisym.ttf", 0), ("simsunb.ttf", 0)]);
    Fonts::with(list.into_iter().filter_map(|(f, i)| Some((map_file(&dir.join(f))?, i))), System { more: None, shape: Some(shape) })
}

/// Letters that join or stack, as Windows itself sets them: drawn four times as large and
/// made small again, which gives them the same soft edges as all the others.
fn shape(word: &str, px: f32) -> Option<(Mask, f32)> {
    const FINE: i32 = 4;
    let name = match word.chars().next()? as u32 {
        0x0900..=0x0DFF => w!("Nirmala UI"),
        0x0E00..=0x0EFF | 0x1780..=0x17FF => w!("Leelawadee UI"),
        0x0F00..=0x0FFF => w!("Microsoft Himalaya"),
        0x1000..=0x109F => w!("Myanmar Text"),
        _ => w!("Segoe UI"),
    };
    let text: Vec<u16> = word.encode_utf16().collect();
    let size = (px * FINE as f32).round() as i32;
    unsafe {
        let font = CreateFontW(-size, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_TT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, name);
        if font.is_invalid() {
            return None;
        }
        let screen = CreateCompatibleDC(None);
        let old = SelectObject(screen, font.into());
        let mut wide = SIZE::default();
        let known = GetTextExtentPoint32W(screen, &text, &mut wide).as_bool();
        SelectObject(screen, old);
        let _ = DeleteDC(screen);
        // Room for what hangs over on every side.
        let (pad, up, down) = (px.ceil() as i32, (px * 1.6).ceil() as i32, px.ceil() as i32);
        let r = rect(-pad, -up, wide.cx / FINE + 2 * pad + 1, up + down);
        let s = known.then(|| Surface::new(r.w * FINE, r.h * FINE).ok()).flatten();
        let mask = s.map(|s| {
            let old = SelectObject(s.dc, font.into());
            SetBkMode(s.dc, TRANSPARENT);
            SetTextColor(s.dc, COLORREF(0xFF_FFFF));
            // A comma at the end of an Arabic word belongs on its left.
            let back = if jie_core::script::has_right(word) { TA_RTLREADING } else { TA_LEFT };
            SetTextAlign(s.dc, TA_BASELINE | back);
            let _ = TextOutW(s.dc, pad * FINE, up * FINE, &text);
            let _ = GdiFlush();
            SelectObject(s.dc, old);
            let all = std::slice::from_raw_parts(s.px, (s.w * s.h) as usize);
            let mut m = Mask::new(r);
            for (i, a) in m.a.iter_mut().enumerate() {
                let (x, y) = (i as i32 % r.w * FINE, i as i32 / r.w * FINE);
                let sum: u32 = (0..FINE * FINE).map(|n| all[((y + n / FINE) * s.w + x + n % FINE) as usize] >> 8 & 0xFF).sum();
                *a = (sum / (FINE * FINE) as u32) as u8;
            }
            m
        });
        let _ = DeleteObject(font.into());
        Some((mask?, wide.cx as f32 / FINE as f32))
    }
}

// ---- state the window procedure shares with the rest --------------------------------

/// Pixels a window shows, in memory GDI can copy from.
struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    px: *mut u32,
    w: i32,
    h: i32,
}

impl Surface {
    fn new(w: i32, h: i32) -> Result<Surface> {
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut px = std::ptr::null_mut();
            let bmp = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut px, None, 0)?;
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, bmp.into());
            Ok(Surface { dc, bmp, old, px: px.cast(), w, h })
        }
    }

    #[allow(clippy::mut_from_ref)]
    fn px(&self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.px, (self.w * self.h) as usize) }
    }
}

impl Surface {
    /// Only the picture, for whoever wants to keep it.
    fn into_bitmap(self) -> HBITMAP {
        let s = std::mem::ManuallyDrop::new(self);
        unsafe {
            SelectObject(s.dc, s.old);
            let _ = DeleteDC(s.dc);
        }
        s.bmp
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

struct Window {
    role: Role,
    r: Rect,
    surf: Option<Surface>,
    cursor: Cursor,
    shown: bool,
    tracking: bool,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Event>,
    wins: HashMap<WinId, Window>,
    /// A panel that has the keyboard, and the window it is from.
    lent: (WinId, isize),
    typing: Option<(WinId, Rect)>,
    /// First half of a character outside the basic plane.
    half: u16,
    click: Option<(Instant, Point, u8, Button)>,
    wheel: f32,
    taskbar: u32,
    tray: bool,
    filming: bool,
    /// The watch for clicks beside a menu is on.
    armed: bool,
    /// When a window was last taken away.
    closed: Option<Instant>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Put an event in line.
pub(super) fn push(e: Event) {
    try_with(|s| s.queue.push_back(e));
}

/// From inside the window procedure, which can run in the middle of anything.
fn try_with(f: impl FnOnce(&mut State)) {
    STATE.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            f(&mut s)
        }
    });
}

fn hwnd(id: WinId) -> HWND {
    // Window handles only ever use their low 32 bits.
    HWND(id as i32 as isize as *mut c_void)
}

fn id_of(h: HWND) -> WinId {
    h.0 as usize as u32
}

fn held(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(k.0 as i32) < 0 }
}

fn mods() -> Mods {
    Mods { ctrl: held(VK_CONTROL), shift: held(VK_SHIFT), alt: held(VK_MENU) }
}

fn key_of(vk: u32) -> Key {
    match VIRTUAL_KEY(vk as u16) {
        VK_ESCAPE => Key::Esc,
        VK_RETURN => Key::Enter,
        VK_TAB => Key::Tab,
        VK_BACK => Key::Back,
        VK_DELETE => Key::Delete,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_SPACE => Key::Space,
        VK_SHIFT => Key::Shift,
        VK_MENU => Key::Alt,
        VK_SNAPSHOT => Key::Print,
        VIRTUAL_KEY(f @ 0x70..=0x87) => Key::F((f - 0x6F) as u8),
        VIRTUAL_KEY(n @ 0x60..=0x69) => Key::Char((b'0' + (n - 0x60) as u8) as char),
        _ => {
            let c = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR) } & 0x7FFF;
            char::from_u32(c).filter(|c| *c > ' ').map_or(Key::Other, |c| Key::Char(c.to_ascii_lowercase()))
        }
    }
}

fn vk_of(k: Key) -> Option<u32> {
    Some(match k {
        Key::Esc => VK_ESCAPE.0 as u32,
        Key::Enter => VK_RETURN.0 as u32,
        Key::Tab => VK_TAB.0 as u32,
        Key::Back => VK_BACK.0 as u32,
        Key::Delete => VK_DELETE.0 as u32,
        Key::Left => VK_LEFT.0 as u32,
        Key::Right => VK_RIGHT.0 as u32,
        Key::Up => VK_UP.0 as u32,
        Key::Down => VK_DOWN.0 as u32,
        Key::Home => VK_HOME.0 as u32,
        Key::End => VK_END.0 as u32,
        Key::PageUp => VK_PRIOR.0 as u32,
        Key::PageDown => VK_NEXT.0 as u32,
        Key::Space => VK_SPACE.0 as u32,
        Key::Print => VK_SNAPSHOT.0 as u32,
        Key::F(n) => 0x6F + n as u32,
        Key::Char(c) => {
            let v = unsafe { VkKeyScanW(u16::try_from(c as u32).ok()?) };
            if v == -1 {
                return None;
            }
            (v & 0xFF) as u32
        }
        Key::Shift | Key::Alt | Key::Other => return None,
    })
}

/// Unfinished or finished text of the input method.
fn composition(h: HWND, what: IME_COMPOSITION_STRING) -> String {
    unsafe {
        let c = ImmGetContext(h);
        let n = ImmGetCompositionStringW(c, what, None, 0).max(0) as usize;
        let mut b = vec![0u16; n / 2];
        ImmGetCompositionStringW(c, what, Some(b.as_mut_ptr().cast()), n as u32);
        let _ = ImmReleaseContext(h, c);
        String::from_utf16_lossy(&b)
    }
}

fn blit(h: HWND, dc: HDC, s: &Surface, r: Rect) {
    let _ = h;
    unsafe {
        let _ = BitBlt(dc, r.x, r.y, r.w, r.h, Some(s.dc), r.x, r.y, SRCCOPY);
    }
}

unsafe extern "system" fn procedure(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let id = id_of(h);
    let role = STATE.with(|s| s.try_borrow().ok().and_then(|s| s.wins.get(&id).map(|w| w.role)));
    let low = |v: isize| (v & 0xFFFF) as i16 as i32;
    let high = |v: isize| (v >> 16 & 0xFFFF) as i16 as i32;
    let screen = |p: Point| {
        let mut q = POINT { x: p.x, y: p.y };
        unsafe {
            let _ = ClientToScreen(h, &mut q);
        }
        pt(q.x, q.y)
    };
    let put = |e: Event| try_with(|s| s.queue.push_back(e));
    let input = |i: Input| put(Event::Input(id, i));
    let typing = || STATE.with(|s| s.try_borrow().is_ok_and(|s| s.typing.is_some()));
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            try_with(|s| {
                if let Some(surf) = s.wins.get(&id).and_then(|w| w.surf.as_ref()) {
                    let p = ps.rcPaint;
                    blit(h, dc, surf, Rect::from_edges(p.left, p.top, p.right, p.bottom));
                }
            });
            let _ = EndPaint(h, &ps);
            return LRESULT(0);
        },
        WM_SETCURSOR if low(lp.0) as u32 == HTCLIENT => {
            let c = STATE.with(|s| s.try_borrow().ok().and_then(|s| s.wins.get(&id).map(|w| w.cursor))).unwrap_or(Cursor::Arrow);
            unsafe { SetCursor(load_cursor(c)) };
            return LRESULT(1);
        }
        WM_MOUSEACTIVATE if matches!(role, Some(Role::Panel | Role::Corner)) => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let p = screen(pt(low(lp.0), high(lp.0)));
            try_with(|s| {
                if let Some(w) = s.wins.get_mut(&id)
                    && !w.tracking
                {
                    w.tracking = true;
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                }
            });
            input(Input::Move(p, mods()));
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            try_with(|s| {
                if let Some(w) = s.wins.get_mut(&id) {
                    w.tracking = false;
                }
            });
            if matches!(role, Some(Role::Pin | Role::Corner)) {
                put(Event::Leave(id));
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            unsafe { SetCapture(h) };
            let at = screen(pt(low(lp.0), high(lp.0)));
            let button = match msg {
                WM_LBUTTONDOWN => Button::Left,
                WM_RBUTTONDOWN => Button::Right,
                _ => Button::Middle,
            };
            let wait = Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
            try_with(|s| {
                let clicks = match s.click {
                    Some((t, p, n, b)) if b == button && t.elapsed() < wait && (p.x - at.x).abs() <= 4 && (p.y - at.y).abs() <= 4 => n + 1,
                    _ => 1,
                };
                s.click = Some((Instant::now(), at, clicks, button));
                s.queue.push_back(Event::Input(id, Input::Down { at, button, clicks, mods: mods() }));
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            if wp.0 as u32 & 0x13 == 0 {
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            let button = match msg {
                WM_LBUTTONUP => Button::Left,
                WM_RBUTTONUP => Button::Right,
                _ => Button::Middle,
            };
            input(Input::Up { at: screen(pt(low(lp.0), high(lp.0))), button, mods: mods() });
            return LRESULT(0);
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let at = pt(low(lp.0), high(lp.0));
            // Sideways it counts the other way round, and does what Shift does.
            let side = msg == WM_MOUSEHWHEEL;
            try_with(|s| {
                // Touchpads send small parts of a notch.
                s.wheel += high(wp.0 as isize) as f32 / if side { -120.0 } else { 120.0 };
                let steps = s.wheel.trunc();
                if steps != 0.0 {
                    s.wheel -= steps;
                    let mods = Mods { shift: side || mods().shift, ..mods() };
                    s.queue.push_back(Event::Input(id, Input::Wheel { at, steps, mods }));
                }
            });
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wp.0 as u32;
            if vk == VK_F4.0 as u32 && held(VK_MENU) {
                put(if role == Some(Role::Overlay) { Event::Input(id, Input::Key(Key::Esc, Mods::default())) } else { Event::Leave(id) });
            } else if vk != VK_PROCESSKEY.0 as u32 {
                let (k, m) = (key_of(vk), mods());
                put(if held(VK_LWIN) || held(VK_RWIN) { Event::MetaKey(id, k, m) } else { Event::Input(id, Input::Key(k, m)) });
            }
            return LRESULT(0);
        }
        // Print Screen only tells when it is let go.
        WM_KEYUP | WM_SYSKEYUP => {
            if wp.0 as u32 == VK_SNAPSHOT.0 as u32 {
                input(Input::Key(Key::Print, mods()));
            } else if wp.0 as u32 == VK_SPACE.0 as u32 && !typing() {
                input(Input::Lift(Key::Space));
            } else if wp.0 as u32 == VK_MENU.0 as u32 {
                input(Input::Lift(Key::Alt));
            }
            return LRESULT(0);
        }
        WM_SYSCHAR => return LRESULT(0),
        WM_CHAR => {
            let c = wp.0 as u16;
            if typing() && c >= 0x20 && c != 0x7F && (!held(VK_CONTROL) || held(VK_MENU)) {
                try_with(|s| {
                    let units = [std::mem::take(&mut s.half), c];
                    if (0xD800..0xDC00).contains(&c) {
                        s.half = c;
                        return;
                    }
                    let t = String::from_utf16_lossy(if units[0] == 0 { &units[1..] } else { &units });
                    s.queue.push_back(Event::Input(id, Input::Text(t)));
                });
            }
            return LRESULT(0);
        }
        // The unfinished text is drawn in place, so the system need not show its own box.
        WM_IME_SETCONTEXT => return unsafe { DefWindowProcW(h, msg, wp, LPARAM(lp.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize))) },
        WM_IME_STARTCOMPOSITION => return LRESULT(0),
        WM_IME_COMPOSITION => {
            let has = |f: IME_COMPOSITION_STRING| lp.0 as u32 & f.0 != 0;
            if has(GCS_RESULTSTR) {
                input(Input::Preedit(String::new(), 0));
                input(Input::Text(composition(h, GCS_RESULTSTR)));
            }
            if has(GCS_COMPSTR) {
                let t = composition(h, GCS_COMPSTR);
                let at = unsafe {
                    let c = ImmGetContext(h);
                    let n = ImmGetCompositionStringW(c, GCS_CURSORPOS, None, 0).max(0) as usize;
                    let _ = ImmReleaseContext(h, c);
                    n
                };
                let at = t.char_indices().scan(0, |n, (i, c)| (std::mem::replace(n, *n + c.len_utf16()) < at).then_some(i + c.len_utf8())).last();
                input(Input::Preedit(t, at.unwrap_or(0)));
            }
            return LRESULT(0);
        }
        WM_IME_ENDCOMPOSITION => {
            input(Input::Preedit(String::new(), 0));
            return LRESULT(0);
        }
        WM_GETOBJECT => {
            if let Some(answer) = super::win_uia::asked(h, wp, lp) {
                return answer;
            }
        }
        WM_DESTROY => super::win_uia::closed(h),
        WM_CLOSE => {
            put(Event::Leave(id));
            return LRESULT(0);
        }
        // Everything is laid out in real pixels already.
        WM_DPICHANGED => return LRESULT(0),
        _ => {}
    }
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

unsafe extern "system" fn helper_procedure(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp.0 == WATCH => {
            let p = cursor_pos();
            let keys = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].map(|k| unsafe { GetAsyncKeyState(k.0 as i32) });
            try_with(|s| {
                // The click that opened the menu may still be held.
                let pressed = s.armed && keys.iter().any(|k| *k != 0);
                s.armed |= keys.iter().all(|k| *k >= 0);
                let menu = s.wins.iter().find(|w| w.1.role == Role::Menu).map(|(id, w)| (*id, w.r));
                match menu {
                    Some((id, r)) if pressed && !r.contains(p) => s.queue.push_back(Event::Leave(id)),
                    Some(_) => {}
                    None => unsafe {
                        let _ = KillTimer(Some(h), WATCH);
                    },
                }
            });
            return LRESULT(0);
        }
        WM_TIMER => {
            unsafe {
                let _ = KillTimer(Some(h), wp.0);
            }
            try_with(|s| s.queue.push_back(Event::Timer(wp.0 as u32 - 1)));
            return LRESULT(0);
        }
        WM_HOTKEY => {
            try_with(|s| s.queue.push_back(Event::Hotkey(wp.0 as u32)));
            return LRESULT(0);
        }
        WM_WAKE => {
            try_with(|s| s.queue.push_back(Event::Wake));
            return LRESULT(0);
        }
        WM_TRAY => {
            let at = cursor_pos();
            match lp.0 as u32 {
                WM_LBUTTONUP => try_with(|s| s.queue.push_back(Event::Tray(false, at))),
                WM_RBUTTONUP => try_with(|s| s.queue.push_back(Event::Tray(true, at))),
                _ => {}
            }
            return LRESULT(0);
        }
        WM_COPYDATA => {
            let d = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
            if d.cbData < 65536 && !d.lpData.is_null() {
                let b = unsafe { std::slice::from_raw_parts(d.lpData.cast::<u8>(), d.cbData as usize) };
                let args = String::from_utf8_lossy(b).split('\0').filter(|a| !a.is_empty()).map(String::from).collect();
                try_with(|s| s.queue.push_back(Event::Command(args)));
            }
            return LRESULT(1);
        }
        _ => {}
    }
    // Explorer restarted: its tray is empty again.
    if STATE.with(|s| s.try_borrow().is_ok_and(|s| s.tray && s.taskbar != 0 && s.taskbar == msg)) {
        show_tray(h, true);
    }
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

fn cursor_pos() -> Point {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    pt(p.x, p.y)
}

fn load_cursor(c: Cursor) -> Option<HCURSOR> {
    let name = match c {
        Cursor::Arrow => IDC_ARROW,
        Cursor::Cross => IDC_CROSS,
        Cursor::Move => IDC_SIZEALL,
        Cursor::Text => IDC_IBEAM,
        Cursor::Hand => IDC_HAND,
        Cursor::SizeNS => IDC_SIZENS,
        Cursor::SizeWE => IDC_SIZEWE,
        Cursor::SizeNWSE => IDC_SIZENWSE,
        Cursor::SizeNESW => IDC_SIZENESW,
        Cursor::Hidden => return None,
    };
    unsafe { LoadCursorW(None, name).ok() }
}

fn icon(size: i32) -> Option<HICON> {
    icon_of(jie_core::panels::logo_image(size))
}

fn icon_of(img: Image) -> Option<HICON> {
    let size = img.w;
    // Icons want straight colour, not premultiplied.
    let px: Vec<u32> = jie_core::codec::rgba(&img).as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes([c[2], c[1], c[0], c[3]])).collect();
    unsafe {
        let color = CreateBitmap(size, size, 1, 32, Some(px.as_ptr().cast()));
        let mask = CreateBitmap(size, size, 1, 1, Some(vec![0u8; (size * size) as usize].as_ptr().cast()));
        let i = CreateIconIndirect(&ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color }).ok();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        i
    }
}

/// The icon and what it says; `how` is whether it is put there or only changed.
fn dress_tray(h: HWND, how: NOTIFY_ICON_MESSAGE, img: Option<Image>, tip: &str) {
    let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, ..Default::default() };
    d.uFlags = NIF_TIP;
    if how == NIM_ADD {
        d.uFlags |= NIF_MESSAGE;
        d.uCallbackMessage = WM_TRAY;
    }
    if let Some(i) = img.and_then(icon_of) {
        d.uFlags |= NIF_ICON;
        d.hIcon = i;
    }
    for (d, c) in d.szTip[..127].iter_mut().zip(tip.encode_utf16()) {
        *d = c;
    }
    unsafe {
        let _ = Shell_NotifyIconW(how, &d);
        let _ = DestroyIcon(d.hIcon);
    }
}

fn tray_size() -> i32 {
    unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16)
}

fn show_tray(h: HWND, on: bool) {
    let d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, ..Default::default() };
    unsafe {
        if !on {
            let _ = Shell_NotifyIconW(NIM_DELETE, &d);
            return;
        }
    }
    dress_tray(h, NIM_ADD, Some(jie_core::panels::logo_image(tray_size())), tr("截 Jie，单击截图", "Jie, click for a screenshot"));
}

// ---- running ------------------------------------------------------------------------

/// While a program starts, Windows turns the pointer into a busy one until it asks for its
/// first message. The second copy never would, and the busy pointer would be in the film.
pub fn settled() {
    unsafe {
        let mut m = MSG::default();
        // There is a place for messages only once somebody has looked.
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
        if PostThreadMessageW(GetCurrentThreadId(), WM_NULL, WPARAM(0), LPARAM(0)).is_ok() {
            let _ = GetMessageW(&mut m, None, 0, 0);
        }
    }
}

pub fn send_to_running(args: &[String]) -> bool {
    unsafe {
        let Ok(h) = FindWindowW(HELPER, RUNNING) else { return false };
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        // So that it may take the keyboard.
        let _ = AllowSetForegroundWindow(pid);
        let text = args.join("\0");
        let d = COPYDATASTRUCT { dwData: 1, cbData: text.len() as u32, lpData: text.as_ptr() as *mut c_void };
        let mut answer = 0;
        SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&raw const d as isize), SMTO_ABORTIFHUNG, 3000, Some(&mut answer));
        answer == 1
    }
}

struct Win {
    helper: HWND,
    /// The place that scrolls, on a screen that can be brighter than white.
    lamp: Option<Lamp>,
    bound: Vec<i32>,
    quit: bool,
}

pub fn run(ask: Ask, resident: bool) -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // More than COM: this also lets files be dragged.
        let _ = OleInitialize(None);
    }
    let mut w = Win::new(ask.out.is_none())?;
    let config = crate::store::load();
    crate::store::speak(&config);
    let mut app = App::new(config, fonts(), resident);
    app.start(&mut w);
    if ask != Ask::default() {
        app.ask(&mut w, ask);
        app.flush(&mut w);
    }
    while !w.quit {
        let mut m = MSG::default();
        unsafe {
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                if m.message == WM_QUIT {
                    w.quit = true;
                }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        while let Some(e) = next(&app) {
            app.on(&mut w, e);
        }
        app.flush(&mut w);
        if !w.quit && with(|s| s.queue.is_empty()) {
            unsafe { MsgWaitForMultipleObjectsEx(None, u32::MAX, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        }
    }
    show_tray(w.helper, false);
    Ok(())
}

fn next(app: &App) -> Option<Event> {
    let all = app.wants_every_move();
    with(|s| {
        loop {
            let e = s.queue.pop_front()?;
            // Only the newest pointer position matters, except while drawing.
            if !all && matches!((&e, s.queue.front()), (Event::Input(a, Input::Move(..)), Some(Event::Input(b, Input::Move(..)))) if a == b) {
                continue;
            }
            return Some(e);
        }
    })
}

fn rect_of(r: RECT) -> Rect {
    Rect::from_edges(r.left, r.top, r.right, r.bottom)
}

/// Every monitor: whole area, area without the taskbar, and interface scale.
fn monitors() -> Vec<(Rect, Rect, f32)> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<(Rect, Rect, f32)>) };
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let (mut x, mut y) = (96, 96);
        unsafe {
            if GetMonitorInfoW(m, &mut i).as_bool() {
                let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
                out.push((rect_of(i.rcMonitor), rect_of(i.rcWork), x as f32 / 96.0));
            }
        }
        true.into()
    }
    let mut v: Vec<(Rect, Rect, f32)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut v as isize));
    }
    v
}

/// Screens that can be brighter than white now, and what white is there: 1.0 for 80 nits.
fn lamps() -> Vec<(Rect, f32)> {
    use windows::Win32::Devices::Display::*;
    #[cfg(debug_assertions)]
    if let Some(w) = std::env::var("JIE_LAMP").ok().and_then(|w| w.parse().ok()) {
        return monitors().iter().map(|m| (m.0, w)).collect();
    }
    let mut out = Vec::new();
    unsafe {
        let (mut np, mut nm) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() {
            return out;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None).is_err() {
            return out;
        }
        for p in &paths[..np as usize] {
            let head = |kind, size: usize| DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: kind,
                size: size as u32,
                adapterId: p.targetInfo.adapterId,
                id: p.targetInfo.id,
            };
            let mut c = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
                header: head(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>()),
                ..Default::default()
            };
            let mut w = DISPLAYCONFIG_SDR_WHITE_LEVEL {
                header: head(DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>()),
                ..Default::default()
            };
            // On, and not merely for colours beyond the usual ones.
            let on = DisplayConfigGetDeviceInfo(&mut c.header) == 0 && c.Anonymous.value & 0b110 == 0b010;
            let m = modes.get(p.sourceInfo.Anonymous.modeInfoIdx as usize);
            let m = m.filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE).map(|m| m.Anonymous.sourceMode);
            if let (true, Some(m)) = (on, m)
                && DisplayConfigGetDeviceInfo(&mut w.header) == 0
            {
                out.push((rect(m.position.x, m.position.y, m.width as i32, m.height as i32), w.SDRWhiteLevel as f32 / 1000.0));
            }
        }
    }
    out
}

/// What white is at a place, if its screen can be brighter than that.
fn lamp_at(r: Rect) -> Option<f32> {
    lamps().into_iter().find(|l| l.0.intersect(&r) == r).map(|l| l.1)
}

/// What such a screen shows, asked from a process of its own: the graphics card's part of it
/// would stay in memory.
struct Lamp {
    r: Rect,
    _run: std::process::Child,
    more: std::process::ChildStdin,
    from: std::process::ChildStdout,
}

impl Lamp {
    fn ask(r: Rect, white: f32) -> Option<Lamp> {
        let of = [r.x, r.y, r.w, r.h].map(|n| n.to_string());
        let mut run = crate::app::apart::start(&["light", &of[0], &of[1], &of[2], &of[3], &white.to_string()]).ok()?;
        let (more, from) = (run.stdin.take()?, run.stdout.take()?);
        Some(Lamp { r, _run: run, more, from })
    }

    fn get(&mut self) -> Option<(Image, Option<Image>)> {
        crate::app::apart::light(&mut self.from).inspect_err(|e| eprintln!("jie: {e}")).ok().filter(|l| (l.0.w, l.0.h) == (self.r.w, self.r.h))
    }
}

fn read_screen(r: Rect) -> Result<Image> {
    let s = Surface::new(r.w, r.h)?;
    unsafe {
        let dc = GetDC(None);
        let ok = BitBlt(s.dc, 0, 0, r.w, r.h, Some(dc), r.x, r.y, SRCCOPY);
        ReleaseDC(None, dc);
        ok?;
        let _ = GdiFlush();
    }
    Ok(Image { w: r.w, h: r.h, px: s.px().iter().map(|p| p | 0xFF00_0000).collect() })
}

/// Path of the program behind a window.
fn program(pid: u32) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let (mut name, mut n) = ([0u16; 512], 512);
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if ok { String::from_utf16_lossy(&name[..n as usize]) } else { String::new() }
    }
}

/// What a program calls itself: the description in its file, else the file's name.
pub fn app_name(path: &str) -> String {
    let stem = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let file = wide(path);
    let found = || unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(file.as_ptr()), None);
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(file.as_ptr()), None, size, data.as_mut_ptr().cast()).ok()?;
        let (mut at, mut n) = (std::ptr::null_mut(), 0);
        if !VerQueryValueW(data.as_ptr().cast(), w!("\\VarFileInfo\\Translation"), &mut at, &mut n).as_bool() || n < 4 {
            return None;
        }
        let lang = *at.cast::<[u16; 2]>();
        let what = wide(&format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", lang[0], lang[1]));
        if !VerQueryValueW(data.as_ptr().cast(), PCWSTR(what.as_ptr()), &mut at, &mut n).as_bool() || n < 2 {
            return None;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(at.cast::<u16>(), n as usize - 1));
        let text = text.trim_matches(['\0', ' ']).to_string();
        // Some put a sentence there.
        (!text.is_empty() && text.chars().count() <= 40).then_some(text)
    };
    if path.is_empty() { String::new() } else { found().unwrap_or(stem) }
}

/// A window without the invisible edge that the system adds to it.
fn frame_of(h: HWND) -> Rect {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(h, &mut r);
        }
    }
    rect_of(r)
}

/// Visible windows, topmost first, without their invisible borders.
fn windows() -> Vec<WinInfo> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<WinInfo>) };
        unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                return true.into();
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
            let style = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            let ghost = WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0;
            if pid == std::process::id() || cloaked != 0 || style & ghost == ghost {
                return true.into();
            }
            let mut name = [0u16; 64];
            let n = GetClassNameW(h, &mut name).max(0) as usize;
            // The desktop itself is not a window to choose.
            if matches!(String::from_utf16_lossy(&name[..n]).as_str(), "Progman" | "WorkerW") {
                return true.into();
            }
            let r = frame_of(h);
            if r.w >= 24 && r.h >= 16 {
                let mut t = [0u16; 128];
                let n = GetWindowTextW(h, &mut t).max(0) as usize;
                out.push(WinInfo { id: h.0 as u64, rect: r, title: String::from_utf16_lossy(&t[..n]), app: program(pid) });
            }
        }
        true.into()
    }
    let mut v: Vec<WinInfo> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&raw mut v as isize));
    }
    v
}

impl Win {
    fn new(listen: bool) -> Result<Win> {
        unsafe {
            let inst: HINSTANCE = GetModuleHandleW(None)?.into();
            let big = icon(GetSystemMetrics(SM_CXICON).max(32)).unwrap_or_default();
            for (name, f) in [(CLASS, procedure as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT), (HELPER, helper_procedure)] {
                let c = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(f),
                    hInstance: inst,
                    hIcon: big,
                    lpszClassName: name,
                    ..Default::default()
                };
                RegisterClassExW(&c);
            }
            let title = if listen { RUNNING } else { PCWSTR::null() };
            let helper = CreateWindowExW(WS_EX_TOOLWINDOW, HELPER, title, WS_POPUP, 0, 0, 0, 0, None, None, Some(inst), None)?;
            with(|s| s.taskbar = RegisterWindowMessageW(w!("TaskbarCreated")));
            Ok(Win { helper, lamp: None, bound: Vec::new(), quit: false })
        }
    }

    fn with_clipboard<R>(&self, f: impl FnOnce() -> Result<R>) -> Result<R> {
        // Another program may be holding it for a moment.
        for n in 0.. {
            match unsafe { OpenClipboard(Some(self.helper)) } {
                Ok(()) => break,
                Err(e) if n == 20 => return Err(e.into()),
                Err(_) => std::thread::sleep(Duration::from_millis(15)),
            }
        }
        let r = f();
        unsafe {
            let _ = CloseClipboard();
        }
        r
    }

    /// Dialogs appear over their owner: put it in the middle of the screen in use.
    fn centre_helper(&self) {
        let p = cursor_pos();
        let c = monitors().iter().find(|m| m.1.contains(p)).map_or(p, |m| m.1.center());
        unsafe {
            let _ = SetWindowPos(self.helper, None, c.x, c.y, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE);
        }
        take_keyboard(self.helper);
    }

    fn show(&self, id: WinId, role: Role) {
        let h = hwnd(id);
        unsafe {
            // Shown only once its pixels are in place, so nothing flashes.
            cloak(h, true);
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            self.put(id, &[]);
            cloak(h, false);
            if matches!(role, Role::Overlay | Role::Menu | Role::Window) {
                take_keyboard(h);
            }
            if role == Role::Menu {
                with(|s| s.armed = false);
                SetTimer(Some(self.helper), WATCH, 60, None);
            }
        }
    }

    /// Copy areas (all of it when none are given) from memory to the window.
    fn put(&self, id: WinId, areas: &[Rect]) {
        let h = hwnd(id);
        unsafe {
            if let Some(ghost) = with(|s| s.wins.get(&id).filter(|w| w.role == Role::Ghost).map(|w| (w.r, w.surf.as_ref().map(|s| s.dc)))) {
                let (r, Some(dc)) = ghost else { return };
                let (at, size, from) = (POINT { x: r.x, y: r.y }, SIZE { cx: r.w, cy: r.h }, POINT::default());
                let how = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                let a = areas.iter().copied().reduce(|a, b| a.union(&b)).unwrap_or(r).intersect(&r).offset(-r.x, -r.y);
                let dirty = RECT { left: a.x, top: a.y, right: a.right(), bottom: a.bottom() };
                let all = UPDATELAYEREDWINDOWINFO {
                    cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                    pptDst: &at,
                    psize: &size,
                    hdcSrc: dc,
                    pptSrc: &from,
                    pblend: &how,
                    dwFlags: ULW_ALPHA,
                    prcDirty: &dirty,
                    ..Default::default()
                };
                let _ = UpdateLayeredWindowIndirect(h, &all);
                return;
            }
            let dc = GetDC(Some(h));
            with(|s| {
                let Some(w) = s.wins.get(&id) else { return };
                let Some(surf) = &w.surf else { return };
                if areas.is_empty() {
                    blit(h, dc, surf, rect(0, 0, surf.w, surf.h));
                }
                for a in areas {
                    let a = a.intersect(&w.r).offset(-w.r.x, -w.r.y);
                    if !a.is_empty() {
                        blit(h, dc, surf, a);
                    }
                }
            });
            ReleaseDC(Some(h), dc);
            let _ = GdiFlush();
        }
    }
}

/// There, but not to be seen.
fn cloak(h: HWND, on: bool) {
    let on: BOOL = on.into();
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_CLOAK, (&raw const on).cast(), 4);
    }
}

fn take_keyboard(h: HWND) {
    unsafe {
        let _ = SetForegroundWindow(h);
        let front = GetForegroundWindow();
        if front != h {
            // Windows holds the keyboard back from programs in the background: ask as the
            // program that has it.
            let (me, other) = (GetCurrentThreadId(), GetWindowThreadProcessId(front, None));
            let _ = AttachThreadInput(me, other, true);
            let _ = BringWindowToTop(h);
            let _ = SetForegroundWindow(h);
            let _ = AttachThreadInput(me, other, false);
        }
        let _ = SetFocus(Some(h));
    }
}

fn global(d: &[u8]) -> Result<HANDLE> {
    unsafe {
        let g = GlobalAlloc(GMEM_MOVEABLE, d.len().max(1))?;
        let p = GlobalLock(g);
        if p.is_null() {
            return Err("out of memory".into());
        }
        std::ptr::copy_nonoverlapping(d.as_ptr(), p.cast(), d.len());
        let _ = GlobalUnlock(g);
        Ok(HANDLE(g.0))
    }
}

fn from_global(h: HANDLE) -> Vec<u8> {
    unsafe {
        let g = HGLOBAL(h.0);
        let p = GlobalLock(g);
        if p.is_null() {
            return Vec::new();
        }
        let v = std::slice::from_raw_parts(p.cast::<u8>(), GlobalSize(g)).to_vec();
        let _ = GlobalUnlock(g);
        v
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn path_of(i: &IShellItem) -> Option<PathBuf> {
    unsafe {
        let p = i.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(PathBuf::from)
    }
}

impl Backend for Win {
    fn capture(&mut self, skip: Skip) -> Result<Capture> {
        let pointer = cursor_pos();
        let wins = windows();
        let own: Vec<WinId> = if skip.own { with(|s| s.wins.iter().filter(|w| w.1.shown).map(|w| *w.0).collect()) } else { Vec::new() };
        for w in &own {
            unsafe {
                let h = hwnd(*w);
                // Windows 10 before 2004 cannot leave a window out: there it goes for a moment.
                if SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE).is_err() {
                    cloak(h, true);
                }
            }
        }
        let bare = skip.icons.then(files::Bare::desktop);
        let fresh = with(|s| s.closed.is_some_and(|t| t.elapsed() < Duration::from_millis(60)));
        if fresh || !own.is_empty() || bare.is_some() {
            // Until the screen shows it that way.
            unsafe {
                let _ = DwmFlush();
                let _ = DwmFlush();
            }
        }
        let mut shots = Vec::new();
        let mut wrong = None;
        let all = monitors();
        let mut from: Vec<Lamp> = lamps().into_iter().filter_map(|(r, white)| Lamp::ask(r, white)).collect();
        for (r, _, scale) in all {
            match read_screen(r) {
                Ok(i) => {
                    let lamp = from.iter().position(|l| l.r == r).map(|n| from.remove(n));
                    // White comes out far too white there any other way.
                    let dark = |i: &Image| i.px.iter().all(|p| *p == 0xFF00_0000);
                    let (i, glow) = lamp.and_then(|mut l| l.get()).filter(|l| !dark(&l.0) || dark(&i)).unwrap_or((i, None));
                    let mut s = Shot::new(i, pt(r.x, r.y), scale);
                    s.glow = glow.filter(|_| skip.bright).map(std::sync::Arc::new);
                    shots.push(s);
                }
                Err(e) => wrong = Some(e),
            }
        }
        drop(bare);
        for w in own {
            unsafe {
                let _ = SetWindowDisplayAffinity(hwnd(w), WDA_NONE);
                cloak(hwnd(w), false);
            }
        }
        match wrong {
            Some(e) => Err(e),
            None => Ok(Capture { shots, wins, pointer }),
        }
    }

    fn grab(&mut self, r: Rect) -> Result<Image> {
        let Some(white) = lamp_at(r) else { return read_screen(r) };
        // One after the other, while something scrolls.
        let again = self.lamp.as_mut().is_some_and(|l| l.r == r && l.more.write_all(b"\n").is_ok());
        if !again {
            self.lamp = Lamp::ask(r, white);
        }
        match self.lamp.as_mut().and_then(|l| l.get()) {
            Some((pic, _)) => Ok(pic),
            None => {
                self.lamp = None;
                read_screen(r)
            }
        }
    }

    fn screen_at(&mut self, p: Point) -> (Rect, f32) {
        let m = monitors();
        m.iter().find(|m| m.0.contains(p)).or(m.first()).map_or((rect(0, 0, 800, 600), 1.0), |m| (m.1, m.2))
    }

    fn pointer(&mut self) -> Point {
        cursor_pos()
    }

    fn open(&mut self, role: Role, r: Rect) -> Result<WinId> {
        let ex = match role {
            Role::Overlay | Role::Menu | Role::Pin => WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            Role::Panel | Role::Corner => WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            Role::Mark | Role::Ghost => WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            Role::Window => WS_EX_APPWINDOW,
        };
        unsafe {
            let inst: HINSTANCE = GetModuleHandleW(None)?.into();
            let h = CreateWindowExW(ex, CLASS, w!("Jie"), WS_POPUP, r.x, r.y, r.w.max(1), r.h.max(1), None, None, Some(inst), None)?;
            if role == Role::Ghost {
                // Under the small windows that lead through a recording.
                for (id, _) in with(|s| s.wins.iter().filter(|w| w.1.role == Role::Panel).map(|w| (*w.0, 0)).collect::<Vec<_>>()) {
                    let _ = SetWindowPos(hwnd(id), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
            let on: BOOL = true.into();
            let _ = DwmSetWindowAttribute(h, DWMWA_TRANSITIONS_FORCEDISABLED, (&raw const on).cast(), 4);
            if matches!(role, Role::Menu | Role::Panel | Role::Window | Role::Corner) {
                // Round corners with a shadow on Windows 11; older ones ignore it.
                let round = DWMWCP_ROUND;
                let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const round).cast(), 4);
            }
            if role == Role::Mark {
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
            }
            // Keys are shortcuts until text is being typed.
            let _ = ImmAssociateContextEx(h, HIMC::default(), 0);
            let id = id_of(h);
            with(|s| s.wins.insert(id, Window { role, r, surf: None, cursor: Cursor::Arrow, shown: false, tracking: false }));
            Ok(id)
        }
    }

    fn close(&mut self, id: WinId) {
        let gone = with(|s| {
            if s.typing.is_some_and(|t| t.0 == id) {
                s.typing = None;
            }
            s.wins.remove(&id)
        });
        if gone.is_some() {
            unsafe {
                let _ = DestroyWindow(hwnd(id));
            }
            with(|s| s.closed = Some(Instant::now()));
        }
    }

    fn place(&mut self, id: WinId, r: Rect) {
        with(|s| {
            if let Some(w) = s.wins.get_mut(&id) {
                if (w.r.w, w.r.h) != (r.w, r.h) {
                    w.surf = None;
                }
                w.r = r;
            }
        });
        unsafe {
            let _ = SetWindowPos(hwnd(id), None, r.x, r.y, r.w.max(1), r.h.max(1), SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOCOPYBITS);
        }
    }

    fn paint(&mut self, id: WinId, areas: &[Rect], f: Paint) {
        let first = with(|s| {
            let w = s.wins.get_mut(&id)?;
            if w.surf.is_none() {
                w.surf = Surface::new(w.r.w.max(1), w.r.h.max(1)).ok();
            }
            let surf = w.surf.as_ref()?;
            for a in areas {
                let mut c = Canvas::new(surf.px(), surf.w as usize, w.r);
                c.clip = a.intersect(&w.r);
                f(&mut c);
            }
            Some((!std::mem::replace(&mut w.shown, true)).then_some(w.role))
        });
        match first {
            Some(Some(role)) => self.show(id, role),
            Some(None) => self.put(id, areas),
            None => {}
        }
    }

    fn cursor(&mut self, id: WinId, c: Cursor) {
        let new = with(|s| s.wins.get_mut(&id).is_some_and(|w| std::mem::replace(&mut w.cursor, c) != c));
        let p = cursor_pos();
        if new && unsafe { WindowFromPoint(POINT { x: p.x, y: p.y }) } == hwnd(id) {
            unsafe { SetCursor(load_cursor(c)) };
        }
    }

    fn text_input(&mut self, id: WinId, caret: Option<Rect>) {
        let (was, r) = with(|s| (s.typing, s.wins.get(&id).map_or(Rect::EMPTY, |w| w.r)));
        if was == caret.map(|c| (id, c)) {
            return;
        }
        with(|s| s.typing = caret.map(|c| (id, c)));
        let h = hwnd(id);
        unsafe {
            let Some(c) = caret else {
                let _ = ImmAssociateContextEx(h, HIMC::default(), 0);
                return;
            };
            if was.is_none() {
                let _ = ImmAssociateContextEx(h, HIMC::default(), IACE_DEFAULT);
            }
            let c = c.offset(-r.x, -r.y);
            let (at, area) = (POINT { x: c.x, y: c.y }, RECT { left: c.x, top: c.y, right: c.right(), bottom: c.bottom() });
            let imc = ImmGetContext(h);
            let _ = ImmSetCompositionWindow(imc, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: at, rcArea: area });
            let _ = ImmSetCandidateWindow(imc, &CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: at, rcArea: area });
            let _ = ImmReleaseContext(h, imc);
        }
    }

    fn focus(&mut self, id: WinId, on: bool) {
        unsafe {
            if on {
                let had = GetForegroundWindow();
                with(|s| s.lent = (id, if s.wins.contains_key(&(had.0 as usize as WinId)) { 0 } else { had.0 as isize }));
                take_keyboard(hwnd(id));
            } else if with(|s| s.lent.0 == id) && GetForegroundWindow() == hwnd(id) {
                let _ = SetForegroundWindow(HWND(with(|s| std::mem::take(&mut s.lent)).1 as *mut c_void));
            }
        }
    }

    fn opacity(&mut self, id: WinId, a: f32) {
        let h = hwnd(id);
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), (a * 255.0).round() as u8, LWA_ALPHA);
        }
        self.put(id, &[]);
    }

    fn click_through(&mut self, id: WinId, on: bool) {
        let h = hwnd(id);
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            if on && ex & WS_EX_LAYERED.0 as isize == 0 {
                self.opacity(id, 1.0);
            }
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let t = WS_EX_TRANSPARENT.0 as isize;
            SetWindowLongPtrW(h, GWL_EXSTYLE, if on { ex | t } else { ex & !t });
        }
    }

    fn window(&mut self, id: u64) -> Option<Rect> {
        let h = HWND(id as *mut _);
        unsafe { (IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool()).then(|| frame_of(h)) }
    }

    fn leave_out(&mut self, id: WinId) -> bool {
        if cfg!(debug_assertions) && std::env::var_os("JIE_SEEN").is_some() {
            return true;
        }
        // Windows 10 has known this since 2004.
        unsafe { SetWindowDisplayAffinity(hwnd(id), WDA_EXCLUDEFROMCAPTURE).is_ok() }
    }

    fn warp(&mut self, p: Point) {
        unsafe {
            let _ = SetCursorPos(p.x, p.y);
        }
    }

    fn copy_image(&mut self, img: &Image) -> Result<()> {
        let (png, dib) = (encode_png(img, Effort::Instant)?, encode_dib(img));
        self.with_clipboard(|| unsafe {
            EmptyClipboard()?;
            // PNG keeps see-through parts for the programs that know it.
            let _ = SetClipboardData(RegisterClipboardFormatW(w!("PNG")), Some(global(&png)?));
            SetClipboardData(CF_DIB.0 as u32, Some(global(&dib)?))?;
            Ok(())
        })
    }

    fn copy_text(&mut self, s: &str) -> Result<()> {
        let d: Vec<u8> = s.replace("\r\n", "\n").replace('\n', "\r\n").encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.with_clipboard(|| unsafe {
            EmptyClipboard()?;
            SetClipboardData(CF_UNICODETEXT.0 as u32, Some(global(&d)?))?;
            Ok(())
        })
    }

    fn copy_file(&mut self, f: &Path) -> Result<()> {
        // Where the names begin, a place, and that they are wide; then the name and two zeros.
        let mut d: Vec<u8> = [20u32, 0, 0, 0, 1].iter().flat_map(|n| n.to_le_bytes()).collect();
        d.extend(std::os::windows::ffi::OsStrExt::encode_wide(f.as_os_str()).chain([0, 0]).flat_map(u16::to_le_bytes));
        self.with_clipboard(|| unsafe {
            EmptyClipboard()?;
            SetClipboardData(CF_HDROP.0 as u32, Some(global(&d)?))?;
            Ok(())
        })
    }

    fn paste_text(&mut self) -> Option<String> {
        let d = self.with_clipboard(|| unsafe { Ok(from_global(GetClipboardData(CF_UNICODETEXT.0 as u32)?)) }).ok()?;
        let u: Vec<u16> = d.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes([b[0], b[1]])).take_while(|c| *c != 0).collect();
        Some(String::from_utf16_lossy(&u).replace("\r\n", "\n"))
    }

    fn paste_image(&mut self) -> Option<Image> {
        self.with_clipboard(|| unsafe {
            if let Ok(h) = GetClipboardData(RegisterClipboardFormatW(w!("PNG")))
                && let Ok(i) = decode_png(&from_global(h))
            {
                return Ok(i);
            }
            if let Ok(h) = GetClipboardData(CF_HDROP.0 as u32) {
                // A picture file copied in Explorer.
                let mut b = [0u16; 1024];
                let n = DragQueryFileW(HDROP(h.0), 0, Some(&mut b)) as usize;
                return crate::app::apart::open(Path::new(&String::from_utf16_lossy(&b[..n])));
            }
            decode_dib(&from_global(GetClipboardData(CF_DIB.0 as u32)?))
        })
        .ok()
    }

    fn scroll(&mut self, at: Point, steps: i32, sideways: bool) -> bool {
        if cursor_pos() != at {
            self.warp(at);
        }
        let (n, way) = if sideways { (120 * steps, MOUSEEVENTF_HWHEEL) } else { (-120 * steps, MOUSEEVENTF_WHEEL) };
        let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { mouseData: n as u32, dwFlags: way, ..Default::default() } } };
        unsafe { SendInput(&[i], size_of::<INPUT>() as i32) == 1 }
    }

    fn can_scroll(&mut self) -> bool {
        true
    }

    fn ask_path(&mut self, suggested: &Path) -> Option<PathBuf> {
        let mut file = [0u16; 1024];
        let name = wide(&suggested.file_name()?.to_string_lossy());
        file[..name.len()].copy_from_slice(&name);
        let dir = suggested.ancestors().skip(1).find(|d| d.is_dir()).map(|d| wide(&d.to_string_lossy())).unwrap_or_else(|| vec![0]);
        let now = suggested.extension().and_then(|e| Format::from_ext(&e.to_string_lossy())).unwrap_or_default();
        // What only some systems can write is offered when it is the chosen one.
        let all: Vec<Format> = FORMATS.into_iter().filter(|f| !f.is_borrowed() || *f == now).collect();
        let kinds: String = all.iter().map(|f| format!("{}\0*.{}\0", f.name(), f.ext())).collect();
        let (kinds, ext) = (wide(&kinds), wide(now.ext()));
        let mut o = Dialogs::OPENFILENAMEW {
            lStructSize: size_of::<Dialogs::OPENFILENAMEW>() as u32,
            hwndOwner: self.helper,
            lpstrFilter: PCWSTR(kinds.as_ptr()),
            nFilterIndex: all.iter().position(|f| *f == now).unwrap_or(0) as u32 + 1,
            lpstrFile: PWSTR(file.as_mut_ptr()),
            nMaxFile: file.len() as u32,
            lpstrInitialDir: PCWSTR(dir.as_ptr()),
            lpstrDefExt: PCWSTR(ext.as_ptr()),
            Flags: Dialogs::OFN_OVERWRITEPROMPT | Dialogs::OFN_EXPLORER | Dialogs::OFN_NOCHANGEDIR,
            ..Default::default()
        };
        unsafe {
            self.centre_helper();
            if !Dialogs::GetSaveFileNameW(&mut o).as_bool() {
                return None;
            }
        }
        let n = file.iter().position(|c| *c == 0)?;
        Some(PathBuf::from(String::from_utf16_lossy(&file[..n])))
    }

    fn ask_folder(&mut self, now: &Path) -> Option<PathBuf> {
        unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            d.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
            let at = now.ancestors().find(|d| d.is_dir()).unwrap_or(now);
            if let Ok(i) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(at.as_os_str()), None) {
                let _ = d.SetFolder(&i);
            }
            self.centre_helper();
            d.Show(Some(self.helper)).ok()?;
            path_of(&d.GetResult().ok()?)
        }
    }

    fn ask_picture(&mut self) -> Option<PathBuf> {
        unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let name = wide(tr("图片", "Pictures"));
            let kinds = w!("*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.tif;*.tiff;*.heic;*.heif;*.avif;*.ico;*.jxr");
            let all = Common::COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: kinds };
            d.SetFileTypes(&[all]).ok()?;
            self.centre_helper();
            d.Show(Some(self.helper)).ok()?;
            path_of(&d.GetResult().ok()?)
        }
    }

    fn open_link(&mut self, url: &str) {
        unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL) };
    }

    fn open_file(&mut self, f: &Path) {
        unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(f.as_os_str()), None, None, SW_SHOWNORMAL) };
    }

    fn drag_out(&mut self, _id: WinId, f: &Path, small: &Image) -> bool {
        files::drag(f, small).unwrap_or_else(|e| {
            eprintln!("jie: {e}");
            false
        })
    }

    fn share(&mut self, id: WinId, f: &Path) {
        if files::share(hwnd(id), f).is_err() {
            self.open_file(f.parent().unwrap_or(f));
        }
    }

    fn wallpaper(&mut self) -> Option<PathBuf> {
        files::wallpaper()
    }

    fn print_key(&mut self, on: bool) -> Result<()> {
        files::print_key(on)
    }

    fn file_menu(&mut self, on: bool) -> Result<()> {
        files::file_menu(on)
    }

    fn hotkeys(&mut self, keys: &[(u32, Hotkey)]) -> Vec<u32> {
        for id in self.bound.drain(..) {
            unsafe {
                let _ = UnregisterHotKey(Some(self.helper), id);
            }
        }
        let mut failed = Vec::new();
        for (id, h) in keys {
            let mut m = MOD_NOREPEAT;
            for (on, f) in [(h.mods.ctrl, MOD_CONTROL), (h.mods.shift, MOD_SHIFT), (h.mods.alt, MOD_ALT), (h.meta, MOD_WIN)] {
                if on {
                    m |= f;
                }
            }
            match vk_of(h.key) {
                Some(vk) if unsafe { RegisterHotKey(Some(self.helper), *id as i32, m, vk) }.is_ok() => self.bound.push(*id as i32),
                _ => failed.push(*id),
            }
        }
        failed
    }

    fn tray(&mut self, on: bool) {
        with(|s| s.tray = on);
        show_tray(self.helper, on);
    }

    fn filming(&mut self, clock: Option<&str>, _: bool) {
        let tip = match clock {
            Some(c) => format!("{} {c}{}", tr("正在录屏", "Recording"), tr("，单击录完", ", click to finish")),
            None => tr("截 Jie，单击截图", "Jie, click for a screenshot").into(),
        };
        let was = with(|s| std::mem::replace(&mut s.filming, clock.is_some()));
        let size = tray_size();
        let img =
            (was != clock.is_some()).then(|| if clock.is_some() { jie_core::film::stop_image(size) } else { jie_core::panels::logo_image(size) });
        dress_tray(self.helper, NIM_MODIFY, img, &tip);
    }

    fn autostart(&mut self, on: bool) -> Result<()> {
        unsafe {
            if on {
                let v = wide(&format!("\"{}\"", std::env::current_exe()?.display()));
                RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Jie"), REG_SZ.0, Some(v.as_ptr().cast()), v.len() as u32 * 2).ok()?;
            } else {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Jie"));
            }
        }
        Ok(())
    }

    fn after(&mut self, ms: u32, token: u32) {
        unsafe { SetTimer(Some(self.helper), token as usize + 1, ms, None) };
    }

    fn waker(&self) -> Box<dyn Fn() + Send> {
        let h = self.helper.0 as usize;
        Box::new(move || unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut c_void)), WM_WAKE, WPARAM(0), LPARAM(0));
        })
    }

    fn reader(&mut self) -> bool {
        super::win_uia::wanted()
    }

    fn describe(&mut self, all: Vec<super::Spoken>) {
        super::win_uia::describe(all);
    }

    fn announce(&mut self, words: &str) {
        super::win_uia::announce(words);
    }

    fn quit(&mut self) {
        self.quit = true;
    }
}

/// The recognition built into Windows 10 and 11.
pub mod ocr {
    use super::super::{Result, slices};
    use super::*;
    use jie_core::words::Row;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    /// The one for the letters that the user reads, where those are not Latin.
    fn for_reader() -> Option<OcrEngine> {
        let want: &[&str] = match jie_core::ui::lang() {
            Lang::Zh => &["zh-Hans", "zh"],
            Lang::Hant => &["zh-Hant", "zh"],
            Lang::Ja => &["ja"],
            Lang::En => &[],
        };
        let all = OcrEngine::AvailableRecognizerLanguages().ok()?;
        let has = |w: &&str| all.clone().into_iter().find(|l| l.LanguageTag().is_ok_and(|t| t.to_string_lossy().starts_with(w)));
        OcrEngine::TryCreateFromLanguage(&want.iter().find_map(has)?).ok()
    }

    pub fn is_for_reader() -> bool {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        for_reader().is_some()
    }

    pub fn read_text(img: &Image, k: i32) -> Result<Vec<Row>> {
        let none = || {
            tr(
                "系统里没有装文字识别，可在 Windows 设置的“语言”里添加",
                "Windows has no text recognition for your languages; add one in Settings, Language",
            )
        };
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        // The Chinese one reads Latin letters too, the English one reads no Chinese.
        let engine = for_reader().or_else(|| OcrEngine::TryCreateFromUserProfileLanguages().ok()).ok_or_else(none)?;
        let max = OcrEngine::MaxImageDimension().unwrap_or(2600) as i32;
        let k = k.min(max / img.w.max(1)).max(1);
        let mut out = Vec::new();
        for (top, part) in slices(img, max / k) {
            let big = part.resized(part.w * k, part.h * k);
            let w = DataWriter::new()?;
            let bytes = unsafe { std::slice::from_raw_parts(big.px.as_ptr().cast::<u8>(), big.px.len() * 4) };
            w.WriteBytes(bytes)?;
            let bmp = SoftwareBitmap::CreateCopyFromBuffer(&w.DetachBuffer()?, BitmapPixelFormat::Bgra8, big.w, big.h)?;
            for line in engine.RecognizeAsync(&bmp)?.join()?.Lines()? {
                let mut row: Option<Row> = None;
                for word in line.Words()? {
                    let b = word.BoundingRect()?;
                    let r = rect(b.X as i32 / k, b.Y as i32 / k + top, b.Width as i32 / k, b.Height as i32 / k);
                    let w = Row::word(r, &word.Text()?.to_string_lossy());
                    match &mut row {
                        Some(row) => row.join(w),
                        None => row = Some(w),
                    }
                }
                out.extend(row);
            }
        }
        Ok(out)
    }
}
