//! macOS: borderless AppKit panels drawn from memory, ScreenCaptureKit for the pixels and
//! Vision for text.

use super::{Backend, Capture, Event, Paint, Result, Role, Skip, WinId};
use crate::app::{App, Ask};
use block2::RcBlock;
use jie_core::canvas::{Canvas, Mask};
use jie_core::codec::{Effort, decode_png, encode_png};
use jie_core::config::Hotkey;
use jie_core::editor::Shot;
use jie_core::geom::{Point, Rect, pt, rect};
use jie_core::image::Image;
use jie_core::input::{Button, Cursor, Input, Key, Mods, WinInfo};
use jie_core::talk::json::{self, Json};
use jie_core::text::{Fonts, System};
use jie_core::ui::{Lang, Taste, tr};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_graphics::*;
use objc2_foundation::*;
use objc2_screen_capture_kit::{
    SCCaptureDynamicRange, SCContentFilter, SCDisplay, SCScreenshotManager, SCShareableContent, SCStreamConfiguration, SCWindow,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ffi::{CStr, CString, c_char, c_void};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

#[path = "mac_files.rs"]
pub mod files;
#[path = "mac_film.rs"]
pub mod film;
#[path = "mac_lens.rs"]
mod lens;

// ---- what the system prefers ------------------------------------------------------

pub fn language() -> String {
    NSLocale::preferredLanguages().firstObject().map_or_else(|| "en".into(), |s| s.to_string())
}

pub fn taste() -> Taste {
    let style = NSUserDefaults::standardUserDefaults().stringForKey(ns_string!("AppleInterfaceStyle"));
    let desk = NSWorkspace::sharedWorkspace();
    Taste {
        dark: style.is_some_and(|s| s.to_string().eq_ignore_ascii_case("dark")),
        strong: desk.accessibilityDisplayShouldIncreaseContrast(),
        colours: None,
        still: desk.accessibilityDisplayShouldReduceMotion(),
    }
}

/// Map a file instead of reading it: fonts are large and little of them is used.
fn map_file(p: &str) -> Option<&'static [u8]> {
    let f = std::fs::File::open(p).ok()?;
    let len = f.metadata().ok()?.len() as usize;
    let at = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0) };
    (at != libc::MAP_FAILED).then(|| unsafe { std::slice::from_raw_parts(at.cast::<u8>(), len) })
}

pub fn fonts() -> Fonts {
    let own = match jie_core::ui::lang() {
        Lang::Hant => ("STHeiti Light.ttc", 0),
        Lang::Ja => ("ヒラギノ角ゴシック W3.ttc", 0),
        _ => ("", 0),
    };
    let list = [
        ("SFNS.ttf", 0),
        ("Helvetica.ttc", 0),
        own,
        ("Hiragino Sans GB.ttc", 0),
        ("STHeiti Light.ttc", 1),
        ("Apple Color Emoji.ttc", 0),
        ("AppleSDGothicNeo.ttc", 0),
        ("Supplemental/Arial Unicode.ttf", 0),
    ];
    let files = list.into_iter().filter(|f| !f.0.is_empty()).filter_map(|(f, i)| Some((map_file(&format!("/System/Library/Fonts/{f}"))?, i)));
    Fonts::with(files, System { more: None, shape: Some(shape) })
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    fn CTLineCreateWithAttributedString(text: &NSAttributedString) -> Option<NonNull<CFType>>;
    fn CTLineGetTypographicBounds(line: &CFType, up: *mut f64, down: *mut f64, between: *mut f64) -> f64;
    fn CTLineDraw(line: &CFType, c: &CGContext);
}

/// Letters that join or stack, as macOS itself sets them.
fn shape(word: &str, px: f32) -> Option<(Mask, f32)> {
    autoreleasepool(|_| unsafe {
        let font = NSFont::systemFontOfSize(px as f64);
        let font: &AnyObject = &font;
        let look = NSDictionary::from_slices(&[NSFontAttributeName], &[font]);
        let text = NSAttributedString::new_with_attributes(&NSString::from_str(word), &look);
        let line = CFRetained::from_raw(CTLineCreateWithAttributedString(&text)?);
        let wide = CTLineGetTypographicBounds(&line, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        // Room for what hangs over on every side.
        let (pad, up, down) = (px.ceil() as i32, (px * 1.6).ceil() as i32, px.ceil() as i32);
        let mut m = Mask::new(rect(-pad, -up, wide.ceil() as i32 + 2 * pad, up + down));
        let (w, h) = (m.r.w as usize, m.r.h as usize);
        // Nothing but coverage: one byte for each pixel.
        let c = CGBitmapContextCreate(m.a.as_mut_ptr().cast(), w, h, 8, w, None, CGImageAlphaInfo::Only.0)?;
        // It would make them bolder than all the letters that Jie draws itself.
        CGContext::set_allows_font_smoothing(Some(&c), false);
        CGContext::set_text_position(Some(&c), pad as f64, down as f64);
        CTLineDraw(&line, &c);
        drop(c);
        Some((m, wide as f32))
    })
}

// ---- the translator of the system ---------------------------------------------------------

type Words =
    unsafe extern "C" fn(*const c_char, *const c_char, *const c_char, *mut c_void, unsafe extern "C" fn(*mut c_void, i32, *const c_char)) -> i32;

/// The library that stands for it lies beside the program. Older systems can't open it.
fn words() -> Option<Words> {
    let at = std::env::current_exe().ok()?.canonicalize().ok()?.parent()?.parent()?.join("Frameworks/words.dylib");
    let at = CString::new(at.to_str()?).ok()?;
    unsafe {
        let h = libc::dlopen(at.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        let f = if h.is_null() { return None } else { libc::dlsym(h, c"jie_words".as_ptr()) };
        (!f.is_null()).then(|| std::mem::transmute::<*mut c_void, Words>(f))
    }
}

/// Without opening it: that would bring all of it into the program that waits.
pub fn has_own_words() -> bool {
    let there = || Some(std::env::current_exe().ok()?.canonicalize().ok()?.parent()?.parent()?.join("Frameworks/words.dylib").is_file());
    NSProcessInfo::processInfo().operatingSystemVersion().majorVersion >= 26 && there() == Some(true)
}

/// Translate texts of one language. 0 is well, 1 the languages have to be fetched first,
/// 2 it doesn't know them, 3 this system has none, 4 something else.
pub fn own_words(from: &str, to: &str, texts: &[&str], take: &mut dyn FnMut(usize, &str)) -> i32 {
    unsafe extern "C" fn tell(whom: *mut c_void, n: i32, t: *const c_char) {
        let (take, t) = unsafe { (&mut *whom.cast::<&mut dyn FnMut(usize, &str)>(), CStr::from_ptr(t).to_string_lossy()) };
        if n < 0 { eprintln!("jie: {t}") } else { take(n as usize, &t) }
    }
    let Some(f) = words() else { return 3 };
    let list = Json::List(texts.iter().map(|t| json::s(*t)).collect()).write();
    let (Ok(a), Ok(b), Ok(c)) = (CString::new(from), CString::new(to), CString::new(list)) else { return 4 };
    let mut take = take;
    unsafe { f(a.as_ptr(), b.as_ptr(), c.as_ptr(), (&raw mut take).cast(), tell) }
}

// ---- screens -----------------------------------------------------------------------

/// macOS counts in points with the origin of each screen shared between all of them. Jie
/// counts in real pixels, so every screen gets its own patch of a pixel plane.
#[derive(Clone, Copy, PartialEq)]
struct Display {
    id: CGDirectDisplayID,
    pts: CGRect,
    px: Rect,
    scale: f64,
}

fn displays() -> Vec<Display> {
    let mut ids = [0u32; 16];
    let mut n = 0;
    unsafe { CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut n) };
    let found: Vec<(u32, CGRect, f64)> = ids[..n as usize]
        .iter()
        .map(|&id| {
            let b = CGDisplayBounds(id);
            let mode = CGDisplayCopyDisplayMode(id);
            let wide = CGDisplayMode::pixel_width(mode.as_deref()) as f64;
            let scale = if wide > 0.0 && b.size.width > 0.0 { (wide / b.size.width).round().max(1.0) } else { 1.0 };
            (id, b, scale)
        })
        .collect();
    let top = found.iter().map(|d| d.2).fold(1.0, f64::max);
    found
        .into_iter()
        .map(|(id, pts, scale)| Display {
            id,
            pts,
            px: rect((pts.origin.x * top) as i32, (pts.origin.y * top) as i32, (pts.size.width * scale) as i32, (pts.size.height * scale) as i32),
            scale,
        })
        .collect()
}

fn inside(d: &Display, p: CGPoint) -> bool {
    let (o, s) = (d.pts.origin, d.pts.size);
    p.x >= o.x && p.y >= o.y && p.x < o.x + s.width && p.y < o.y + s.height
}

fn to_px(ds: &[Display], p: CGPoint) -> Point {
    let Some(d) = ds.iter().find(|d| inside(d, p)).or(ds.first()) else { return pt(p.x as i32, p.y as i32) };
    pt(d.px.x + ((p.x - d.pts.origin.x) * d.scale).floor() as i32, d.px.y + ((p.y - d.pts.origin.y) * d.scale).floor() as i32)
}

fn display_of(ds: &[Display], p: Point) -> Option<&Display> {
    ds.iter().find(|d| d.px.contains(p)).or_else(|| {
        ds.iter().min_by_key(|d| {
            let c = d.px.center();
            (c.x - p.x).abs().max((c.y - p.y).abs())
        })
    })
}

/// Area in points, origin at the top left of the main screen.
fn to_points(ds: &[Display], r: Rect) -> CGRect {
    let Some(d) = display_of(ds, r.center()) else { return CGRect::default() };
    CGRect {
        origin: CGPoint { x: d.pts.origin.x + (r.x - d.px.x) as f64 / d.scale, y: d.pts.origin.y + (r.y - d.px.y) as f64 / d.scale },
        size: CGSize { width: r.w as f64 / d.scale, height: r.h as f64 / d.scale },
    }
}

/// AppKit counts from the bottom of the main screen.
fn flip(r: CGRect) -> NSRect {
    let h = CGDisplayBounds(CGMainDisplayID()).size.height;
    NSRect::new(NSPoint::new(r.origin.x, h - r.origin.y - r.size.height), NSSize::new(r.size.width, r.size.height))
}

fn mouse() -> CGPoint {
    let p = NSEvent::mouseLocation();
    CGPoint { x: p.x, y: CGDisplayBounds(CGMainDisplayID()).size.height - p.y }
}

// ---- state the views share with the rest ----------------------------------------------

struct Window {
    role: Role,
    r: Rect,
    win: Retained<NSPanel>,
    view: Retained<View>,
    px: Vec<u32>,
    shown: bool,
    /// The window that had the keyboard when this one took it.
    before: Option<WinId>,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Event>,
    wins: HashMap<WinId, Window>,
    displays: Vec<Display>,
    typing: Option<(WinId, Rect)>,
    wheel: [f64; 2],
    /// The event that pressed the button, which is what starts a drag.
    press: Option<Retained<NSEvent>>,
    /// A file was let go: whether somebody took it.
    dropped: Option<bool>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// A place on the desktop as the system counts: in points, from the bottom.
pub(super) fn on_screen(r: Rect) -> NSRect {
    with(|s| flip(to_points(&s.displays, r)))
}

pub(super) fn push(e: Event) {
    STATE.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            s.queue.push_back(e)
        }
    });
}

fn mods(f: NSEventModifierFlags) -> Mods {
    Mods {
        ctrl: f.contains(NSEventModifierFlags::Command),
        shift: f.contains(NSEventModifierFlags::Shift),
        alt: f.contains(NSEventModifierFlags::Option),
    }
}

/// Virtual key codes: positions on the keyboard, the same on every layout.
const CODES: &[(u16, Key)] = &[
    (53, Key::Esc),
    (36, Key::Enter),
    (76, Key::Enter),
    (48, Key::Tab),
    (51, Key::Back),
    (117, Key::Delete),
    (123, Key::Left),
    (124, Key::Right),
    (126, Key::Up),
    (125, Key::Down),
    (115, Key::Home),
    (119, Key::End),
    (116, Key::PageUp),
    (121, Key::PageDown),
    (49, Key::Space),
    (122, Key::F(1)),
    (120, Key::F(2)),
    (99, Key::F(3)),
    (118, Key::F(4)),
    (96, Key::F(5)),
    (97, Key::F(6)),
    (98, Key::F(7)),
    (100, Key::F(8)),
    (101, Key::F(9)),
    (109, Key::F(10)),
    (103, Key::F(11)),
    (111, Key::F(12)),
];

/// Where the characters of a US keyboard sit, for global shortcuts.
const LETTERS: &[(char, u16)] = &[
    ('a', 0),
    ('s', 1),
    ('d', 2),
    ('f', 3),
    ('h', 4),
    ('g', 5),
    ('z', 6),
    ('x', 7),
    ('c', 8),
    ('v', 9),
    ('b', 11),
    ('q', 12),
    ('w', 13),
    ('e', 14),
    ('r', 15),
    ('y', 16),
    ('t', 17),
    ('1', 18),
    ('2', 19),
    ('3', 20),
    ('4', 21),
    ('6', 22),
    ('5', 23),
    ('=', 24),
    ('9', 25),
    ('7', 26),
    ('-', 27),
    ('8', 28),
    ('0', 29),
    (']', 30),
    ('o', 31),
    ('u', 32),
    ('[', 33),
    ('i', 34),
    ('p', 35),
    ('l', 37),
    ('j', 38),
    ('\'', 39),
    ('k', 40),
    (';', 41),
    ('\\', 42),
    (',', 43),
    ('/', 44),
    ('n', 45),
    ('m', 46),
    ('.', 47),
    ('`', 50),
];

fn key_of(e: &NSEvent) -> Key {
    let code = e.keyCode();
    if let Some(k) = CODES.iter().find(|c| c.0 == code) {
        return k.1;
    }
    let typed = e.charactersIgnoringModifiers().and_then(|s| s.to_string().chars().next());
    // Under a Russian or Greek layout the key still means its Latin letter.
    let latin = typed.filter(|c| c.is_ascii_graphic()).or_else(|| LETTERS.iter().find(|l| l.1 == code).map(|l| l.0));
    latin.map_or(Key::Other, |c| Key::Char(c.to_ascii_lowercase()))
}

// ---- view ---------------------------------------------------------------------------------

struct ViewState {
    id: Cell<WinId>,
    marked: RefCell<String>,
    cursor: Cell<Cursor>,
    area: RefCell<Option<Retained<NSTrackingArea>>>,
}

define_class!(
    // SAFETY: NSView may be subclassed, and nothing here breaks its rules.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "JieView"]
    #[ivars = ViewState]
    struct View;

    unsafe impl NSObjectProtocol for View {}

    impl View {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method_id(accessibilityChildren))]
        fn children(&self) -> Option<Retained<NSArray>> {
            Some(super::mac_reader::children(self.ivars().id.get()))
        }

        #[unsafe(method_id(accessibilityFocusedUIElement))]
        fn focused_part(&self) -> Option<Retained<AnyObject>> {
            super::mac_reader::focused(self.ivars().id.get()).map(Into::into)
        }

        #[unsafe(method_id(accessibilityHitTest:))]
        fn hit_part(&self, p: NSPoint) -> Option<Retained<AnyObject>> {
            super::mac_reader::hit(self.ivars().id.get(), p).map(Into::into)
        }

        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw(&self, dirty: NSRect) {
            self.draw_pixels(dirty);
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking(&self) {
            if let Some(a) = self.ivars().area.take() {
                self.removeTrackingArea(&a);
            }
            let what = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::MouseMoved
                | NSTrackingAreaOptions::ActiveAlways
                | NSTrackingAreaOptions::InVisibleRect;
            let a = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), self.bounds(), what, Some(self), None) };
            self.addTrackingArea(&a);
            self.ivars().area.replace(Some(a));
            unsafe { msg_send![super(self), updateTrackingAreas] }
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursors(&self) {
            self.addCursorRect_cursor(self.bounds(), &cursor_for(self.ivars().cursor.get()));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            self.moved(e);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            self.moved(e);
        }

        #[unsafe(method(rightMouseDragged:))]
        fn right_dragged(&self, e: &NSEvent) {
            self.moved(e);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            let id = self.ivars().id.get();
            if with(|s| s.wins.get(&id).is_some_and(|w| matches!(w.role, Role::Pin | Role::Corner))) {
                push(Event::Leave(id));
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            self.pressed(e, Button::Left, true);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            self.pressed(e, Button::Left, false);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_down(&self, e: &NSEvent) {
            self.pressed(e, Button::Right, true);
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_up(&self, e: &NSEvent) {
            self.pressed(e, Button::Right, false);
        }

        #[unsafe(method(otherMouseDown:))]
        fn other_down(&self, e: &NSEvent) {
            self.pressed(e, Button::Middle, true);
        }

        #[unsafe(method(otherMouseUp:))]
        fn other_up(&self, e: &NSEvent) {
            self.pressed(e, Button::Middle, false);
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            // Sideways does what Shift does.
            for (i, d) in [e.scrollingDeltaY(), e.scrollingDeltaX()].into_iter().enumerate().filter(|d| d.1 != 0.0) {
                // A trackpad reports points, a wheel reports lines.
                let steps = with(|s| {
                    s.wheel[i] += if e.hasPreciseScrollingDeltas() { d / 30.0 } else { d.signum() * d.abs().clamp(1.0, 3.0) };
                    let n = s.wheel[i].trunc();
                    s.wheel[i] -= n;
                    n
                });
                if steps != 0.0 {
                    let m = mods(e.modifierFlags());
                    self.send(Input::Wheel { at: self.at(e), steps: steps as f32, mods: Mods { shift: m.shift || i == 1, ..m } });
                }
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            let typing = with(|s| s.typing.is_some());
            if typing {
                let busy = !self.ivars().marked.borrow().is_empty();
                // The input method sees the key first. Unfinished text keeps Enter, Esc and
                // the arrows for itself.
                if !busy {
                    self.key(e);
                }
                self.interpretKeyEvents(&NSArray::from_slice(&[e]));
            } else {
                self.key(e);
            }
        }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, e: &NSEvent) {
            if key_of(e) == Key::Space && with(|s| s.typing.is_none()) {
                self.send(Input::Lift(Key::Space));
            }
        }

        // Keys held with Command come here instead of keyDown.
        #[unsafe(method(performKeyEquivalent:))]
        fn key_equivalent(&self, e: &NSEvent) -> bool {
            self.key(e);
            true
        }

        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, e: &NSEvent) {
            if matches!(e.keyCode(), 56 | 60) && e.modifierFlags().contains(NSEventModifierFlags::Shift) {
                self.send(Input::Key(Key::Shift, mods(e.modifierFlags())));
            }
            if matches!(e.keyCode(), 58 | 61) {
                let down = e.modifierFlags().contains(NSEventModifierFlags::Option);
                self.send(if down { Input::Key(Key::Alt, mods(e.modifierFlags())) } else { Input::Lift(Key::Alt) });
            }
        }

        // Editing commands were handled as keys already.
        #[unsafe(method(doCommandBySelector:))]
        fn do_command(&self, _: Sel) {}
    }

    unsafe impl NSDraggingSource for View {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn allowed(&self, _: &NSDraggingSession, _: NSDraggingContext) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn let_go(&self, _: &NSDraggingSession, _: NSPoint, done: NSDragOperation) {
            with(|s| s.dropped = Some(done != NSDragOperation::None));
            // Whoever waits for events waits for this as well.
            nudge();
        }
    }

    unsafe impl NSTextInputClient for View {
        #[unsafe(method(insertText:replacementRange:))]
        fn insert_text(&self, text: &AnyObject, _: NSRange) {
            self.ivars().marked.borrow_mut().clear();
            self.send(Input::Preedit(String::new(), 0));
            let t: String = plain(text).chars().filter(|c| !c.is_control()).collect();
            if !t.is_empty() {
                self.send(Input::Text(t));
            }
        }

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        fn set_marked(&self, text: &AnyObject, sel: NSRange, _: NSRange) {
            let t = plain(text);
            let mut units = 0;
            let at = t.char_indices().find(|(_, c)| {
                let here = units >= sel.location;
                units += c.len_utf16();
                here
            });
            let at = at.map_or(t.len(), |c| c.0);
            self.ivars().marked.replace(t.clone());
            self.send(Input::Preedit(t, at));
        }

        #[unsafe(method(unmarkText))]
        fn unmark(&self) {
            self.ivars().marked.borrow_mut().clear();
            self.send(Input::Preedit(String::new(), 0));
        }

        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            NSRange::new(0, 0)
        }

        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            let n = self.ivars().marked.borrow().encode_utf16().count();
            if n == 0 { NSRange::new(NSNotFound as usize, 0) } else { NSRange::new(0, n) }
        }

        #[unsafe(method(hasMarkedText))]
        fn has_marked(&self) -> bool {
            !self.ivars().marked.borrow().is_empty()
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        fn substring(&self, _: NSRange, _: NSRangePointer) -> Option<Retained<NSAttributedString>> {
            None
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn valid_attributes(&self) -> Retained<NSArray<NSAttributedStringKey>> {
            NSArray::new()
        }

        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        fn first_rect(&self, _: NSRange, _: NSRangePointer) -> NSRect {
            with(|s| s.typing.map_or(NSRect::ZERO, |t| flip(to_points(&s.displays, t.1))))
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn character_index(&self, _: NSPoint) -> usize {
            0
        }
    }
);

fn plain(text: &AnyObject) -> String {
    if let Some(s) = text.downcast_ref::<NSString>() {
        return s.to_string();
    }
    text.downcast_ref::<NSAttributedString>().map_or_else(String::new, |s| s.string().to_string())
}

impl View {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<View> {
        let this = View::alloc(mtm).set_ivars(ViewState {
            id: Cell::new(0),
            marked: RefCell::default(),
            cursor: Cell::new(Cursor::Arrow),
            area: RefCell::new(None),
        });
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn send(&self, i: Input) {
        push(Event::Input(self.ivars().id.get(), i));
    }

    /// Where the pointer was when it happened. By now it may be elsewhere.
    fn at(&self, e: &NSEvent) -> Point {
        let p = e.CGEvent().map_or_else(mouse, |c| CGEvent::location(Some(&c)));
        with(|s| to_px(&s.displays, p))
    }

    fn moved(&self, e: &NSEvent) {
        self.send(Input::Move(self.at(e), mods(e.modifierFlags())));
    }

    fn pressed(&self, e: &NSEvent, button: Button, down: bool) {
        // Control and click is the right button on a Mac.
        let f = e.modifierFlags();
        let button = if button == Button::Left && f.contains(NSEventModifierFlags::Control) { Button::Right } else { button };
        let (at, mods) = (self.at(e), mods(f));
        with(|s| s.press = down.then(|| e.retain()));
        self.send(if down { Input::Down { at, button, clicks: e.clickCount().clamp(1, 9) as u8, mods } } else { Input::Up { at, button, mods } });
        let id = self.ivars().id.get();
        if down
            && with(|s| s.wins.get(&id).is_some_and(|w| !matches!(w.role, Role::Panel | Role::Corner)))
            && let Some(w) = self.window()
        {
            w.makeKeyWindow();
        }
    }

    fn key(&self, e: &NSEvent) {
        let (k, f) = (key_of(e), e.modifierFlags());
        let id = self.ivars().id.get();
        push(if f.contains(NSEventModifierFlags::Control) { Event::MetaKey(id, k, mods(f)) } else { Event::Input(id, Input::Key(k, mods(f))) });
    }

    fn draw_pixels(&self, dirty: NSRect) {
        let Some(ctx) = NSGraphicsContext::currentContext() else { return };
        let ctx = ctx.CGContext();
        let id = self.ivars().id.get();
        let bounds = self.bounds();
        STATE.with(|s| {
            let Ok(s) = s.try_borrow() else { return };
            let Some(w) = s.wins.get(&id) else { return };
            let Some(img) = (unsafe { borrowed_image(&w.px, w.r.w, w.r.h) }) else { return };
            CGContext::clip_to_rect(Some(&ctx), dirty);
            CGContext::set_interpolation_quality(Some(&ctx), CGInterpolationQuality::None);
            CGContext::set_blend_mode(Some(&ctx), CGBlendMode::Copy);
            // Pictures are drawn upwards: turn the page over.
            CGContext::concat_ctm(Some(&ctx), CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: -1.0, tx: 0.0, ty: bounds.size.height });
            CGContext::draw_image(Some(&ctx), bounds, Some(&img));
        });
    }
}

fn srgb() -> Option<CFRetained<CGColorSpace>> {
    CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))
}

/// Our memory as a system picture, without copying. Must not outlive `px`.
unsafe fn borrowed_image(px: &[u32], w: i32, h: i32) -> Option<CFRetained<CGImage>> {
    let space = srgb()?;
    let info = CGBitmapInfo(CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0);
    let data = unsafe { CGDataProvider::with_data(std::ptr::null_mut(), px.as_ptr().cast(), px.len() * 4, None) }?;
    unsafe {
        CGImage::new(
            w as usize,
            h as usize,
            8,
            32,
            w as usize * 4,
            Some(&space),
            info,
            Some(&data),
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
}

fn cursor_for(c: Cursor) -> Retained<NSCursor> {
    match c {
        Cursor::Cross => NSCursor::crosshairCursor(),
        Cursor::Move => NSCursor::openHandCursor(),
        Cursor::Text => NSCursor::IBeamCursor(),
        Cursor::Hand => NSCursor::pointingHandCursor(),
        #[allow(deprecated)]
        Cursor::SizeNS => NSCursor::resizeUpDownCursor(),
        #[allow(deprecated)]
        Cursor::SizeWE => NSCursor::resizeLeftRightCursor(),
        Cursor::SizeNWSE | Cursor::SizeNESW => diagonal(c),
        Cursor::Arrow | Cursor::Hidden => NSCursor::arrowCursor(),
    }
}

/// Diagonal arrows became public in macOS 15.
fn diagonal(c: Cursor) -> Retained<NSCursor> {
    let class = NSCursor::class();
    let has: bool = unsafe { msg_send![class, respondsToSelector: sel!(frameResizeCursorFromPosition:inDirections:)] };
    if !has {
        return NSCursor::crosshairCursor();
    }
    let at = if c == Cursor::SizeNWSE { NSCursorFrameResizePosition::TopLeft } else { NSCursorFrameResizePosition::TopRight };
    NSCursor::frameResizeCursorFromPosition_inDirections(at, NSCursorFrameResizeDirections::All)
}

define_class!(
    // SAFETY: NSPanel may be subclassed, and nothing here breaks its rules.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "JiePanel"]
    struct Panel;

    impl Panel {
        // Borderless windows refuse the keyboard unless told otherwise.
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_be_key(&self) -> bool {
            true
        }

        #[unsafe(method(resignKeyWindow))]
        fn resign_key(&self) {
            unsafe { msg_send![super(self), resignKeyWindow] }
            let n = self.windowNumber() as WinId;
            if STATE.with(|s| s.try_borrow().is_ok_and(|s| s.wins.get(&n).is_some_and(|w| w.role == Role::Menu))) {
                push(Event::Leave(n));
            }
        }

        // Pins are put aside, off the screen, during a long screenshot.
        #[unsafe(method(constrainFrameRect:toScreen:))]
        fn constrain(&self, r: NSRect, _: Option<&NSScreen>) -> NSRect {
            r
        }
    }
);

define_class!(
    // SAFETY: NSObject has no rules for subclasses.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "JieTray"]
    struct TrayTarget;

    impl TrayTarget {
        #[unsafe(method(clicked:))]
        fn clicked(&self, _: Option<&AnyObject>) {
            let Some(e) = NSApplication::sharedApplication(self.mtm()).currentEvent() else { return };
            let menu = e.r#type() == NSEventType::RightMouseUp || e.modifierFlags().contains(NSEventModifierFlags::Control);
            let at = with(|s| to_px(&s.displays, mouse()));
            push(Event::Tray(menu, at));
        }
    }
);

// ---- global shortcuts ------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventTypeSpec {
    class: u32,
    kind: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32,
        n: usize,
        list: *const EventTypeSpec,
        data: *mut c_void,
        out: *mut *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(code: u32, mods: u32, id: HotKeyId, target: *mut c_void, options: u32, out: *mut *mut c_void) -> i32;
    fn UnregisterEventHotKey(key: *mut c_void) -> i32;
    fn GetEventParameter(e: *mut c_void, name: u32, kind: u32, actual: *mut u32, size: usize, got: *mut usize, out: *mut c_void) -> i32;
}

extern "C" fn hot_key(_: *mut c_void, e: *mut c_void, _: *mut c_void) -> i32 {
    let mut id = HotKeyId::default();
    let (name, kind) = (u32::from_be_bytes(*b"----"), u32::from_be_bytes(*b"hkid"));
    let size = size_of::<HotKeyId>();
    unsafe { GetEventParameter(e, name, kind, std::ptr::null_mut(), size, std::ptr::null_mut(), (&raw mut id).cast()) };
    push(Event::Hotkey(id.id));
    0
}

// ---- running ------------------------------------------------------------------------------

fn socket_path() -> PathBuf {
    std::env::temp_dir().join(format!("jie-{}.sock", unsafe { libc::getuid() }))
}

pub fn send_to_running(args: &[String]) -> bool {
    let Ok(mut s) = UnixStream::connect(socket_path()) else { return false };
    s.write_all(args.join("\0").as_bytes()).is_ok()
}

/// Wake the event loop from any thread.
fn nudge() {
    let e = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
        NSEventType::ApplicationDefined,
        NSPoint::ZERO,
        NSEventModifierFlags::empty(),
        0.0,
        0,
        None,
        0,
        0,
        0,
    );
    let Some(e) = e else { return };
    // SAFETY: posting events is the one thing AppKit allows from other threads.
    unsafe {
        let app: Option<Retained<NSObject>> = msg_send![NSApplication::class(), sharedApplication];
        if let Some(app) = app {
            let _: () = msg_send![&app, postEvent: &*e, atStart: false];
        }
    }
}

struct Mac {
    mtm: MainThreadMarker,
    app: Retained<NSApplication>,
    timers: Vec<(Instant, u32)>,
    bound: Vec<*mut c_void>,
    tray: Option<(Retained<NSStatusItem>, Retained<TrayTarget>)>,
    /// What ScreenCaptureKit calls the screens, kept because asking is slow.
    known: Vec<(CGDirectDisplayID, Retained<SCDisplay>)>,
    commands: Arc<Mutex<Vec<Vec<String>>>>,
    /// The system's keys that Jie has for itself.
    taken: Vec<i32>,
    /// The menu for sharing, for as long as it may be open.
    picker: Option<Retained<NSSharingServicePicker>>,
    quit: bool,
}

pub fn run(ask: Ask, resident: bool) -> Result<()> {
    let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let delegate = files::Delegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    unsafe { app.setServicesProvider(Some(&delegate)) };
    app.finishLaunching();
    let commands: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    let listen = ask.out.is_none();
    if listen {
        let _ = std::fs::remove_file(socket_path());
        if let Ok(l) = UnixListener::bind(socket_path()) {
            let to = commands.clone();
            std::thread::spawn(move || {
                for mut s in l.incoming().flatten() {
                    let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
                    let mut t = String::new();
                    let _ = s.read_to_string(&mut t);
                    to.lock().unwrap().push(t.split('\0').filter(|a| !a.is_empty()).map(String::from).collect());
                    nudge();
                }
            });
        }
    }
    let spec = EventTypeSpec { class: u32::from_be_bytes(*b"keyb"), kind: 5 };
    unsafe { InstallEventHandler(GetApplicationEventTarget(), hot_key, 1, &spec, std::ptr::null_mut(), std::ptr::null_mut()) };
    let mut m = Mac {
        mtm,
        app,
        timers: Vec::new(),
        bound: Vec::new(),
        tray: None,
        known: Vec::new(),
        commands,
        taken: Vec::new(),
        picker: None,
        quit: false,
    };
    with(|s| s.displays = displays());
    let config = crate::store::load();
    crate::store::speak(&config);
    let mut app = App::new(config, fonts(), resident);
    autoreleasepool(|_| {
        app.start(&mut m);
        if ask != Ask::default() {
            app.ask(&mut m, ask);
            app.flush(&mut m);
        }
    });
    while !m.quit {
        autoreleasepool(|_| {
            m.wait();
            while let Some(e) = next(&app) {
                app.on(&mut m, e);
            }
            app.flush(&mut m);
        });
    }
    m.taken.iter().for_each(|id| files::system_key(*id, false));
    if listen {
        let _ = std::fs::remove_file(socket_path());
    }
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

impl Mac {
    /// Handle system events; sleeps only when nothing is waiting for the program.
    fn wait(&mut self) {
        let idle = with(|s| s.queue.is_empty());
        self.pump(idle);
        self.app.updateWindows();
        for c in std::mem::take(&mut *self.commands.lock().unwrap()) {
            push(Event::Command(c));
        }
        let now = Instant::now();
        self.timers.retain(|t| {
            if t.0 <= now {
                push(Event::Timer(t.1));
            }
            t.0 > now
        });
    }

    fn pump(&mut self, idle: bool) {
        let next = self.timers.iter().map(|t| t.0).min();
        let mut until = match (idle, next) {
            (false, _) => NSDate::distantPast(),
            (true, None) => NSDate::distantFuture(),
            (true, Some(t)) => NSDate::dateWithTimeIntervalSinceNow(t.saturating_duration_since(Instant::now()).as_secs_f64()),
        };
        while let Some(e) =
            self.app.nextEventMatchingMask_untilDate_inMode_dequeue(NSEventMask::Any, Some(&until), unsafe { NSDefaultRunLoopMode }, true)
        {
            if e.r#type() == NSEventType::ApplicationDefined {
                push(Event::Wake);
            } else {
                self.app.sendEvent(&e);
            }
            until = NSDate::distantPast();
        }
    }

    /// Pixels of an area in points of one screen; the whole screen without an area.
    fn shoot(&mut self, d: &Display, part: Option<CGRect>, without: &NSArray<SCWindow>) -> Result<Image> {
        let size = part.map_or(d.pts.size, |p| p.size);
        let (w, h) = ((size.width * d.scale).round(), (size.height * d.scale).round());
        let img = if AnyClass::get(c"SCScreenshotManager").is_some() {
            unsafe {
                let c = SCStreamConfiguration::new();
                c.setColorSpaceName(kCGColorSpaceSRGB);
                if let Some(p) = part {
                    c.setSourceRect(p);
                }
                come(self.ask(d, (w, h), &c, without)?)?
            }
        } else {
            let whole = old_capture(d.id).ok_or("the system gave no picture")?;
            match part {
                Some(p) => {
                    let k = d.scale;
                    let r = CGRect {
                        origin: CGPoint { x: p.origin.x * k, y: p.origin.y * k },
                        size: CGSize { width: p.size.width * k, height: p.size.height * k },
                    };
                    CGImage::with_image_in_rect(Some(&whole), r).ok_or("the system gave no picture")?
                }
                None => whole,
            }
        };
        let mut out = pixels(&img, w as i32, h as i32)?;
        out.make_opaque();
        Ok(out)
    }

    /// The picture comes later, through what this gives back.
    unsafe fn ask(&mut self, d: &Display, size: (f64, f64), c: &SCStreamConfiguration, without: &NSArray<SCWindow>) -> Result<Coming> {
        let screen = self.screen(d.id)?;
        unsafe {
            let filter = SCContentFilter::initWithDisplay_excludingWindows(SCContentFilter::alloc(), &screen, without);
            c.setWidth(size.0 as usize);
            c.setHeight(size.1 as usize);
            c.setShowsCursor(false);
            let (tx, rx) = mpsc::channel();
            let done = RcBlock::new(move |img: *mut CGImage, err: *mut NSError| {
                // A picture is safe to hand to another thread; the sender forgets it.
                let img = NonNull::new(img).map(|i| Handed(CFRetained::retain(i)));
                let _ = tx.send(img.ok_or_else(|| why(err)));
            });
            SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(&filter, c, Some(&done));
            Ok(rx)
        }
    }

    /// The light of a screen that can be brighter than white. Numbers that go up to five
    /// times white, as a good screen shows it, however far this one is turned down now.
    fn lamp(&mut self, d: &Display, without: &NSArray<SCWindow>) -> Result<Coming> {
        unsafe {
            let c = SCStreamConfiguration::new();
            c.setCaptureDynamicRange(SCCaptureDynamicRange::HDRCanonicalDisplay);
            c.setPixelFormat(u32::from_be_bytes(*b"l10r"));
            c.setColorSpaceName(kCGColorSpaceDisplayP3_PQ);
            self.ask(d, (d.px.w as f64, d.px.h as f64), &c, without)
        }
    }

    /// Whether the screen can be brighter than white now or after turning something down.
    fn shines(&self, d: &Display) -> bool {
        let full = flip(CGRect { origin: d.pts.origin, size: d.pts.size });
        let at = |s: &NSScreen| (s.frame().origin.x - full.origin.x).abs() < 1.0 && (s.frame().origin.y - full.origin.y).abs() < 1.0;
        let found = NSScreen::screens(self.mtm).iter().find(|s| at(s));
        tried() || found.is_some_and(|s| s.maximumPotentialExtendedDynamicRangeColorComponentValue() > 1.0)
    }

    /// What there is on the screen, as ScreenCaptureKit sees it.
    fn content(desktop: bool) -> Result<Retained<SCShareableContent>> {
        let (tx, rx) = mpsc::channel();
        let done = RcBlock::new(move |c: *mut SCShareableContent, err: *mut NSError| {
            let c = unsafe { Retained::retain(c) }.map(Handed);
            let _ = tx.send(c.ok_or_else(|| why(err)));
        });
        unsafe { SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(!desktop, true, &done) };
        Ok(rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "the system did not answer")??.0)
    }

    /// The windows to leave out. Finder has one over each screen for the icons.
    fn left_out(skip: Skip) -> Result<Retained<NSArray<SCWindow>>> {
        let own = skip.own && with(|s| s.wins.values().any(|w| w.shown));
        if !(own || skip.icons) || AnyClass::get(c"SCShareableContent").is_none() {
            return Ok(NSArray::new());
        }
        let (me, icons) = (std::process::id() as i32, CGWindowLevelForKey(CGWindowLevelKey::DesktopIconWindowLevelKey) as isize);
        let out =
            |w: &SCWindow| unsafe { (own && w.owningApplication().is_some_and(|a| a.processID() == me)) || (skip.icons && w.windowLayer() == icons) };
        let all: Vec<Retained<SCWindow>> = unsafe { Self::content(true)?.windows() }.iter().filter(|w| out(w)).collect();
        Ok(NSArray::from_retained_slice(&all))
    }

    fn screen(&mut self, id: CGDirectDisplayID) -> Result<Retained<SCDisplay>> {
        if let Some(d) = self.known.iter().find(|k| k.0 == id) {
            return Ok(d.1.clone());
        }
        let c = Self::content(false)?;
        self.known = unsafe { c.displays() }.iter().map(|d| (unsafe { d.displayID() }, d)).collect();
        self.known.iter().find(|k| k.0 == id).map(|d| d.1.clone()).ok_or_else(|| "this screen cannot be captured".into())
    }

    /// A dialog needs Jie to be the front program.
    fn come_forward(&self) {
        // The successor of this call only exists from macOS 14 on.
        #[allow(deprecated)]
        self.app.activateIgnoringOtherApps(true);
    }

    fn view(&self, id: WinId) -> Option<(Retained<NSPanel>, Retained<View>)> {
        with(|s| s.wins.get(&id).map(|w| (w.win.clone(), w.view.clone())))
    }

    /// Whether the system lets us look at the screen; asks the person once if not.
    fn may_look(&self) -> Result<()> {
        if CGPreflightScreenCaptureAccess() {
            return Ok(());
        }
        CGRequestScreenCaptureAccess();
        Err(tr(
            "先在“系统设置、隐私与安全性、录屏”里允许 Jie，再重新打开它",
            "allow Jie in System Settings, Privacy & Security, Screen Recording, then open it again",
        )
        .into())
    }
}

/// Whether the system tells how much brighter than white a screen is: macOS 15 on Apple's
/// own processors.
pub fn lamps() -> bool {
    let there = || Some(AnyClass::get(c"SCStreamConfiguration")?.metaclass().responds_to(sel!(streamConfigurationWithPreset:)));
    cfg!(target_arch = "aarch64") && there() == Some(true)
}

/// For trying it on a screen that is never brighter than white.
fn tried() -> bool {
    cfg!(debug_assertions) && std::env::var_os("JIE_LAMP").is_some()
}

type Coming = mpsc::Receiver<std::result::Result<Handed<CFRetained<CGImage>>, String>>;

fn come(from: Coming) -> Result<CFRetained<CGImage>> {
    Ok(from.recv_timeout(Duration::from_secs(5)).map_err(|_| "the system did not answer")??.0)
}

/// How much brighter than white the places of a screen are. In `pic`, which was taken beside
/// it, those get their colour back: taken the usual way, all of them are nearly white.
fn lit(light: CFRetained<CGImage>, pic: &mut Image) -> Result<Option<Image>> {
    let (w, h) = (pic.w as usize, pic.h as usize);
    // Light itself, 1.0 being white, in half floats.
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceExtendedLinearSRGB })).ok_or("no colour space")?;
    let info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order16Little.0 | CGImageComponentInfo::Float.0;
    let mut px = vec![[0u16; 4]; w * h];
    let ctx = unsafe { CGBitmapContextCreate(px.as_mut_ptr().cast(), w, h, 16, w * 8, Some(&space), info) }.ok_or("cannot read the picture")?;
    let all = CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: w as f64, height: h as f64 } };
    CGContext::set_blend_mode(Some(&ctx), CGBlendMode::Copy);
    CGContext::draw_image(Some(&ctx), all, Some(&light));
    drop(ctx);
    let (seen, glow) = jie_core::light::Light::new(1.0).split(pic.w, pic.h, &|y| &px[y * w..(y + 1) * w]);
    if let Some(g) = &glow {
        for ((p, s), g) in pic.px.iter_mut().zip(&seen.px).zip(&g.px) {
            if *g != 0xFF00_0000 {
                *p = *s;
            }
        }
    }
    Ok(glow)
}

/// Something the system hands from its thread to ours, used by one of them at a time.
struct Handed<T>(T);
unsafe impl<T> Send for Handed<T> {}

fn why(e: *mut NSError) -> String {
    unsafe { e.as_ref() }.map_or_else(|| "the system gave no picture".into(), |e| e.localizedDescription().to_string())
}

/// For macOS before 14. Newer ones no longer offer it to new programs, so it is asked for
/// by name.
fn old_capture(id: CGDirectDisplayID) -> Option<CFRetained<CGImage>> {
    unsafe {
        let f = libc::dlsym(libc::RTLD_DEFAULT, c"CGDisplayCreateImage".as_ptr());
        if f.is_null() {
            return None;
        }
        let f: extern "C" fn(CGDirectDisplayID) -> *mut CGImage = std::mem::transmute(f);
        NonNull::new(f(id)).map(|p| CFRetained::from_raw(p))
    }
}

fn pixels(img: &CGImage, w: i32, h: i32) -> Result<Image> {
    let mut out = Image::new(w, h);
    let space = srgb().ok_or("no colour space")?;
    let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    // Whatever colours the screen can show, files without a profile are taken as sRGB.
    let ctx = unsafe { CGBitmapContextCreate(out.px.as_mut_ptr().cast(), w as usize, h as usize, 8, w as usize * 4, Some(&space), info) }
        .ok_or("cannot read the picture")?;
    let all = CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: w as f64, height: h as f64 } };
    CGContext::set_blend_mode(Some(&ctx), CGBlendMode::Copy);
    CGContext::draw_image(Some(&ctx), all, Some(img));
    drop(ctx);
    Ok(out)
}

/// Visible windows, topmost first.
fn windows(ds: &[Display], one: Option<u32>) -> Vec<WinInfo> {
    let what = match one {
        Some(_) => CGWindowListOption::OptionIncludingWindow,
        None => CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
    };
    let Some(list) = CGWindowListCopyWindowInfo(what, one.unwrap_or(kCGNullWindowID)) else { return Vec::new() };
    // SAFETY: documented to be an array of dictionaries with string keys.
    let list: &CFArray<CFDictionary<CFString, CFType>> = unsafe { list.cast_unchecked() };
    let me = std::process::id() as i64;
    let num = |d: &CFDictionary<CFString, CFType>, k: &CFString| d.get(k).and_then(|v| v.downcast::<CFNumber>().ok()).and_then(|n| n.as_f64());
    let mut out = Vec::new();
    for d in list.iter() {
        let (pid, layer, alpha) = unsafe { (num(&d, kCGWindowOwnerPID), num(&d, kCGWindowLayer), num(&d, kCGWindowAlpha)) };
        // Layers: 0 windows, 101 menus; the Dock and the menu bar lie between.
        if pid.is_some_and(|p| p as i64 == me) || alpha.is_some_and(|a| a < 0.05) || layer.is_none_or(|l| !(0.0..=101.0).contains(&l)) {
            continue;
        }
        let Some(b) = d.get(unsafe { kCGWindowBounds }).and_then(|v| v.downcast::<CFDictionary>().ok()) else { continue };
        let mut r = CGRect::default();
        if !unsafe { CGRectMakeWithDictionaryRepresentation(Some(&b), &mut r) } {
            continue;
        }
        let c = CGPoint { x: r.origin.x + r.size.width / 2.0, y: r.origin.y + r.size.height / 2.0 };
        let Some(s) = ds.iter().find(|d| inside(d, c)) else { continue };
        let r = rect(
            s.px.x + ((r.origin.x - s.pts.origin.x) * s.scale) as i32,
            s.px.y + ((r.origin.y - s.pts.origin.y) * s.scale) as i32,
            (r.size.width * s.scale) as i32,
            (r.size.height * s.scale) as i32,
        );
        // The Dock lies over the whole screen, seen or not.
        let sheet = layer != Some(0.0) && r.w >= s.px.w && r.h >= s.px.h;
        if r.w >= 24 && r.h >= 16 && !sheet {
            let title = d.get(unsafe { kCGWindowName }).and_then(|v| v.downcast::<CFString>().ok()).map_or_else(String::new, |s| s.to_string());
            let app = d.get(unsafe { kCGWindowOwnerName }).and_then(|v| v.downcast::<CFString>().ok()).map_or_else(String::new, |s| s.to_string());
            let id = unsafe { num(&d, kCGWindowNumber) }.unwrap_or(0.0) as u64;
            out.push(WinInfo { id, rect: r, title, app });
        }
    }
    out
}

fn tray_art() -> Image {
    let art = jie_core::ui::icon_mask(jie_core::ui::Icon::Spotlight, 36);
    let mut img = Image::new(36, 36);
    Canvas::on(&mut img, pt(0, 0)).mask(&art, 0, 0, 0xFF000000);
    img
}

/// A template is coloured by the menu bar to fit.
fn set_tray(b: &NSStatusBarButton, img: &Image, template: bool) {
    if let Some(i) = encode_png(img, Effort::Small).ok().and_then(|d| NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&d))) {
        i.setSize(NSSize::new(18.0, 18.0));
        i.setTemplate(template);
        b.setImage(Some(&i));
    }
}

impl Backend for Mac {
    fn capture(&mut self, skip: Skip) -> Result<Capture> {
        self.may_look()?;
        let ds = displays();
        if with(|s| s.displays != ds) {
            self.known.clear();
            with(|s| s.displays = ds.clone());
        }
        let pointer = self.pointer();
        let wins = windows(&ds, None);
        let without = Self::left_out(skip).unwrap_or_default();
        let mut shots = Vec::new();
        for d in &ds {
            let lamp = (skip.bright && lamps() && self.shines(d)).then(|| self.lamp(d, &without));
            let mut pic = self.shoot(d, None, &without)?;
            let glow = match lamp.map(|l| lit(come(l?)?, &mut pic)) {
                Some(Err(e)) => {
                    eprintln!("jie: {e}");
                    None
                }
                g => g.and_then(|g| g.ok()).flatten(),
            };
            let mut s = Shot::new(pic, pt(d.px.x, d.px.y), d.scale as f32);
            s.glow = glow.map(Arc::new);
            shots.push(s);
        }
        Ok(Capture { shots, wins, pointer })
    }

    fn grab(&mut self, r: Rect) -> Result<Image> {
        let ds = with(|s| s.displays.clone());
        let d = *display_of(&ds, r.center()).ok_or("no screen")?;
        let mut p = to_points(&ds, r);
        (p.origin.x, p.origin.y) = (p.origin.x - d.pts.origin.x, p.origin.y - d.pts.origin.y);
        self.shoot(&d, Some(p), &NSArray::new())
    }

    fn screen_at(&mut self, p: Point) -> (Rect, f32) {
        let ds = with(|s| {
            s.displays = displays();
            s.displays.clone()
        });
        let Some(d) = display_of(&ds, p) else { return (rect(0, 0, 800, 600), 1.0) };
        // Without the menu bar and the Dock.
        let screens = NSScreen::screens(self.mtm);
        let free = screens.iter().find_map(|s| {
            let (f, v) = (s.frame(), s.visibleFrame());
            let full = flip(CGRect { origin: d.pts.origin, size: d.pts.size });
            ((f.origin.x - full.origin.x).abs() < 1.0 && (f.origin.y - full.origin.y).abs() < 1.0).then(|| {
                let k = d.scale;
                rect(
                    d.px.x + ((v.origin.x - f.origin.x) * k) as i32,
                    d.px.y + ((f.origin.y + f.size.height - v.origin.y - v.size.height) * k) as i32,
                    (v.size.width * k) as i32,
                    (v.size.height * k) as i32,
                )
            })
        });
        (free.unwrap_or(d.px), d.scale as f32)
    }

    fn pointer(&mut self) -> Point {
        with(|s| to_px(&s.displays, mouse()))
    }

    fn open(&mut self, role: Role, r: Rect) -> Result<WinId> {
        let frame = with(|s| flip(to_points(&s.displays, r)));
        // Taking the keyboard without making Jie the front program: the window being
        // captured keeps its active look.
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let win: Retained<Panel> = unsafe {
            msg_send![
                super(Panel::alloc(self.mtm).set_ivars(())),
                initWithContentRect: frame,
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: false
            ]
        };
        let win: Retained<NSPanel> = Retained::into_super(win);
        unsafe { win.setReleasedWhenClosed(false) };
        win.setLevel(match role {
            Role::Overlay => NSScreenSaverWindowLevel,
            Role::Menu => NSPopUpMenuWindowLevel + 1,
            Role::Panel | Role::Mark => NSPopUpMenuWindowLevel,
            Role::Pin | Role::Corner | Role::Ghost => NSStatusWindowLevel,
            Role::Window => NSFloatingWindowLevel,
        });
        win.setHidesOnDeactivate(false);
        win.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        win.setAnimationBehavior(NSWindowAnimationBehavior::None);
        win.setHasShadow(!matches!(role, Role::Overlay | Role::Mark | Role::Ghost));
        win.setAcceptsMouseMovedEvents(true);
        win.setIgnoresMouseEvents(matches!(role, Role::Mark | Role::Ghost));
        // The tool window of a long screenshot must not take the keyboard from the page.
        win.setBecomesKeyOnlyIfNeeded(matches!(role, Role::Panel | Role::Corner | Role::Ghost));
        // Nothing to see until the first picture is in place.
        win.setOpaque(false);
        win.setBackgroundColor(Some(&NSColor::clearColor()));
        win.setColorSpace(Some(&NSColorSpace::sRGBColorSpace()));
        let view = View::new(self.mtm, NSRect::new(NSPoint::ZERO, frame.size));
        if matches!(role, Role::Menu | Role::Panel | Role::Window | Role::Corner) {
            view.setWantsLayer(true);
            if let Some(l) = view.layer() {
                l.setCornerRadius(10.0);
                l.setMasksToBounds(true);
            }
        }
        let id = win.windowNumber() as WinId;
        view.ivars().id.set(id);
        win.setContentView(Some(&view));
        with(|s| s.wins.insert(id, Window { role, r, win, view, px: Vec::new(), shown: false, before: None }));
        Ok(id)
    }

    fn close(&mut self, id: WinId) {
        let gone = with(|s| {
            if s.typing.is_some_and(|t| t.0 == id) {
                s.typing = None;
            }
            s.wins.remove(&id)
        });
        if let Some(w) = gone {
            let had_keys = w.win.isKeyWindow();
            w.win.orderOut(None);
            w.win.close();
            // After its menu a pin has the keyboard again.
            if had_keys && let Some((win, _)) = w.before.and_then(|b| self.view(b)) {
                win.makeKeyWindow();
            }
        }
    }

    fn place(&mut self, id: WinId, r: Rect) {
        let Some((win, _)) = self.view(id) else { return };
        let frame = with(|s| {
            if let Some(w) = s.wins.get_mut(&id) {
                if (w.r.w, w.r.h) != (r.w, r.h) {
                    w.px.clear();
                }
                w.r = r;
            }
            flip(to_points(&s.displays, r))
        });
        win.setFrame_display(frame, false);
    }

    fn paint(&mut self, id: WinId, areas: &[Rect], f: Paint) {
        let Some((win, view)) = self.view(id) else { return };
        let (first, dirty) = with(|s| {
            let scale = s.wins.get(&id).and_then(|w| display_of(&s.displays, w.r.center())).map_or(1.0, |d| d.scale);
            let Some(w) = s.wins.get_mut(&id) else { return (None, Vec::new()) };
            let len = (w.r.w.max(1) * w.r.h.max(1)) as usize;
            w.px.resize(len, 0);
            let mut dirty = Vec::new();
            for a in areas {
                let a = a.intersect(&w.r);
                let mut c = Canvas::new(&mut w.px, w.r.w.max(1) as usize, w.r);
                c.clip = a;
                f(&mut c);
                dirty.push(NSRect::new(
                    NSPoint::new((a.x - w.r.x) as f64 / scale, (a.y - w.r.y) as f64 / scale),
                    NSSize::new(a.w as f64 / scale, a.h as f64 / scale),
                ));
            }
            ((!std::mem::replace(&mut w.shown, true)).then_some(w.role), dirty)
        });
        for d in dirty {
            view.setNeedsDisplayInRect(d);
        }
        view.displayIfNeeded();
        match first {
            Some(Role::Overlay | Role::Menu | Role::Window) => {
                let before = with(|s| s.wins.iter().find(|w| *w.0 != id && w.1.win.isKeyWindow()).map(|w| *w.0));
                with(|s| s.wins.get_mut(&id).map(|w| w.before = before));
                // Jie is never the front program, so the window asks for the keyboard itself.
                win.orderFrontRegardless();
                win.makeKeyWindow();
                win.makeFirstResponder(Some(&view));
            }
            Some(_) => win.orderFrontRegardless(),
            None => {}
        }
    }

    fn cursor(&mut self, id: WinId, c: Cursor) {
        let Some((win, view)) = self.view(id) else { return };
        if view.ivars().cursor.replace(c) != c {
            win.invalidateCursorRectsForView(&view);
            cursor_for(c).set();
        }
    }

    fn text_input(&mut self, id: WinId, caret: Option<Rect>) {
        let was = with(|s| std::mem::replace(&mut s.typing, caret.map(|c| (id, c))));
        if was.is_some() != caret.is_some()
            && let Some((_, view)) = self.view(id)
            && let Some(c) = view.inputContext()
        {
            if caret.is_some() {
                c.activate();
            } else {
                view.ivars().marked.borrow_mut().clear();
                c.discardMarkedText();
            }
        }
    }

    fn focus(&mut self, id: WinId, on: bool) {
        let Some((win, view)) = self.view(id) else { return };
        if on {
            win.makeKeyWindow();
            win.makeFirstResponder(Some(&view));
        } else if win.isKeyWindow() {
            // The program in front has it again once this one is gone for a moment.
            win.orderOut(None);
            win.orderFrontRegardless();
        }
    }

    fn opacity(&mut self, id: WinId, a: f32) {
        if let Some((win, _)) = self.view(id) {
            win.setAlphaValue(a as f64);
        }
    }

    fn click_through(&mut self, id: WinId, on: bool) {
        if let Some((win, _)) = self.view(id) {
            win.setIgnoresMouseEvents(on);
        }
    }

    fn window(&mut self, id: u64) -> Option<Rect> {
        with(|s| windows(&s.displays, Some(id as u32))).first().map(|w| w.rect)
    }

    fn leave_out(&mut self, _id: WinId) -> bool {
        // The recorder does it, told their numbers.
        true
    }

    fn warp(&mut self, p: Point) {
        let r = with(|s| to_points(&s.displays, rect(p.x, p.y, 1, 1)));
        CGWarpMouseCursorPosition(r.origin);
        // Otherwise the mouse is dead for a quarter of a second.
        CGAssociateMouseAndMouseCursorPosition(true);
    }

    fn copy_image(&mut self, img: &Image) -> Result<()> {
        let png = NSData::with_bytes(&encode_png(img, Effort::Instant)?);
        let p = NSPasteboard::generalPasteboard();
        p.clearContents();
        unsafe {
            if !p.setData_forType(Some(&png), NSPasteboardTypePNG) {
                return Err(tr("剪贴板不让写", "the clipboard refused it").into());
            }
            // Some older programs only take TIFF.
            if img.px.len() < 30_000_000
                && let Some(t) = NSBitmapImageRep::imageRepWithData(&png).and_then(|r| r.TIFFRepresentation())
            {
                p.setData_forType(Some(&t), NSPasteboardTypeTIFF);
            }
        }
        Ok(())
    }

    fn copy_text(&mut self, s: &str) -> Result<()> {
        let p = NSPasteboard::generalPasteboard();
        p.clearContents();
        unsafe { p.setString_forType(&NSString::from_str(s), NSPasteboardTypeString) };
        Ok(())
    }

    fn copy_file(&mut self, f: &Path) -> Result<()> {
        let p = NSPasteboard::generalPasteboard();
        p.clearContents();
        if files::put_file(&p, f) { Ok(()) } else { Err(tr("剪贴板不让写", "the clipboard refused it").into()) }
    }

    fn paste_text(&mut self) -> Option<String> {
        unsafe { NSPasteboard::generalPasteboard().stringForType(NSPasteboardTypeString) }.map(|s| s.to_string())
    }

    fn paste_image(&mut self) -> Option<Image> {
        let p = NSPasteboard::generalPasteboard();
        // First of all, because Finder adds a picture of the file's icon.
        if let Some(f) = files::copied_file(&p) {
            return crate::app::apart::open(&f).ok();
        }
        unsafe {
            if let Some(d) = p.dataForType(NSPasteboardTypePNG) {
                return decode_png(&d.to_vec()).ok();
            }
            let d = p.dataForType(NSPasteboardTypeTIFF)?;
            let png = NSBitmapImageRep::imageRepWithData(&d)?.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())?;
            decode_png(&png.to_vec()).ok()
        }
    }

    fn scroll(&mut self, at: Point, steps: i32, sideways: bool) -> bool {
        if !CGPreflightPostEventAccess() {
            // Shows the system's own question; the answer counts from the next try.
            CGRequestPostEventAccess();
            return false;
        }
        if self.pointer() != at {
            self.warp(at);
        }
        let (down, right) = if sideways { (0, -3 * steps) } else { (-3 * steps, 0) };
        let Some(e) = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Line, 2, down, right, 0) else { return false };
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&e));
        true
    }

    fn can_scroll(&mut self) -> bool {
        true
    }

    fn ask_path(&mut self, suggested: &Path) -> Option<PathBuf> {
        let p = NSSavePanel::savePanel(self.mtm);
        p.setNameFieldStringValue(&NSString::from_str(&suggested.file_name()?.to_string_lossy()));
        if let Some(d) = suggested.ancestors().skip(1).find(|d| d.is_dir()) {
            p.setDirectoryURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(&d.to_string_lossy()))));
        }
        self.come_forward();
        let ok = p.runModal() == NSModalResponseOK;
        ok.then(|| p.URL()).flatten().and_then(|u| u.path()).map(|p| PathBuf::from(p.to_string()))
    }

    fn ask_folder(&mut self, now: &Path) -> Option<PathBuf> {
        let p = NSOpenPanel::openPanel(self.mtm);
        p.setCanChooseDirectories(true);
        p.setCanChooseFiles(false);
        p.setCanCreateDirectories(true);
        if let Some(d) = now.ancestors().find(|d| d.is_dir()) {
            p.setDirectoryURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(&d.to_string_lossy()))));
        }
        self.come_forward();
        let ok = p.runModal() == NSModalResponseOK;
        ok.then(|| p.URL()).flatten().and_then(|u| u.path()).map(|p| PathBuf::from(p.to_string()))
    }

    fn ask_picture(&mut self) -> Option<PathBuf> {
        let p = NSOpenPanel::openPanel(self.mtm);
        // Its successor needs one more framework.
        #[allow(deprecated)]
        p.setAllowedFileTypes(Some(&NSArray::from_slice(&[ns_string!("public.image")])));
        self.come_forward();
        let ok = p.runModal() == NSModalResponseOK;
        ok.then(|| p.URL()).flatten().and_then(|u| u.path()).map(|p| PathBuf::from(p.to_string()))
    }

    fn open_link(&mut self, url: &str) {
        if let Some(u) = NSURL::URLWithString(&NSString::from_str(url)) {
            NSWorkspace::sharedWorkspace().openURL(&u);
        }
    }

    fn open_file(&mut self, f: &Path) {
        files::open(f);
    }

    fn drag_out(&mut self, id: WinId, f: &Path, small: &Image) -> bool {
        let Some((_, view)) = self.view(id) else { return false };
        let Some(press) = with(|s| {
            s.dropped = None;
            s.press.take()
        }) else {
            return false;
        };
        let scale = with(|s| s.wins.get(&id).and_then(|w| display_of(&s.displays, w.r.center())).map_or(1.0, |d| d.scale));
        if files::drag(&view, &press, f, small, scale).is_none() {
            return false;
        }
        loop {
            if let Some(d) = with(|s| s.dropped.take()) {
                return d;
            }
            self.pump(true);
        }
    }

    fn share(&mut self, id: WinId, f: &Path) {
        if let Some((_, view)) = self.view(id) {
            self.come_forward();
            self.picker = Some(files::share(&view, f));
        }
    }

    fn wallpaper(&mut self) -> Option<PathBuf> {
        files::wallpaper(self.mtm)
    }

    fn locked(&self) -> bool {
        !CGPreflightScreenCaptureAccess()
    }

    fn unlock(&mut self) {
        // Puts Jie on the list there.
        CGRequestScreenCaptureAccess();
        self.open_link("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture");
    }

    fn hotkeys(&mut self, keys: &[(u32, Hotkey)]) -> Vec<u32> {
        for (id, c) in files::SYSTEM_KEYS {
            let want = keys.iter().any(|k| k.1 == Hotkey { mods: Mods { ctrl: true, shift: true, alt: false }, meta: false, key: Key::Char(c) });
            if want != self.taken.contains(&id) {
                files::system_key(id, want);
                self.taken.retain(|t| *t != id);
                self.taken.extend(want.then_some(id));
            }
        }
        for k in self.bound.drain(..) {
            unsafe { UnregisterEventHotKey(k) };
        }
        let mut failed = Vec::new();
        for (id, h) in keys {
            let code = match h.key {
                Key::Char(c) => LETTERS.iter().find(|l| l.0 == c).map(|l| l.1),
                k => CODES.iter().find(|c| c.1 == k).map(|c| c.0),
            };
            let m = (h.mods.ctrl as u32) << 8 | (h.mods.shift as u32) << 9 | (h.mods.alt as u32) << 11 | (h.meta as u32) << 12;
            let mut out = std::ptr::null_mut();
            let name = HotKeyId { signature: u32::from_be_bytes(*b"jie "), id: *id };
            let ok = code.is_some_and(|c| unsafe { RegisterEventHotKey(c as u32, m, name, GetApplicationEventTarget(), 0, &mut out) } == 0);
            if ok { self.bound.push(out) } else { failed.push(*id) }
        }
        failed
    }

    fn tray(&mut self, on: bool) {
        let bar = NSStatusBar::systemStatusBar();
        if let Some((item, _)) = self.tray.take() {
            bar.removeStatusItem(&item);
        }
        if !on {
            return;
        }
        let item = bar.statusItemWithLength(NSSquareStatusItemLength);
        let target: Retained<TrayTarget> = unsafe { msg_send![super(TrayTarget::alloc(self.mtm).set_ivars(())), init] };
        if let Some(b) = item.button(self.mtm) {
            set_tray(&b, &tray_art(), true);
            b.setToolTip(Some(&NSString::from_str(tr("截 Jie，单击截图", "Jie, click for a screenshot"))));
            unsafe {
                b.setTarget(Some(&target));
                b.setAction(Some(sel!(clicked:)));
            }
            b.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
        }
        self.tray = Some((item, target));
    }

    fn filming(&mut self, clock: Option<&str>, _: bool) {
        let Some((item, _)) = &self.tray else { return };
        let Some(b) = item.button(self.mtm) else { return };
        // The time stands beside the icon, and the item is as wide as that needs.
        item.setLength(if clock.is_some() { NSVariableStatusItemLength } else { NSSquareStatusItemLength });
        b.setImagePosition(if clock.is_some() { NSCellImagePosition::ImageLeft } else { NSCellImagePosition::ImageOnly });
        b.setTitle(&NSString::from_str(&clock.map_or(String::new(), |c| format!(" {c}"))));
        if b.image().is_some_and(|i| i.isTemplate()) == clock.is_some() {
            let img = if clock.is_some() { jie_core::film::stop_image(36) } else { tray_art() };
            set_tray(&b, &img, clock.is_none());
        }
        let tip = if clock.is_some() {
            tr("正在录屏，单击录完", "Recording, click to finish")
        } else {
            tr("截 Jie，单击截图", "Jie, click for a screenshot")
        };
        b.setToolTip(Some(&NSString::from_str(tip)));
    }

    fn autostart(&mut self, on: bool) -> Result<()> {
        let file = crate::store::home().join("Library/LaunchAgents/io.github.eggfine.jie.plist");
        if !on {
            return match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        }
        std::fs::create_dir_all(file.parent().unwrap())?;
        let exe = std::env::current_exe()?.display().to_string().replace('&', "&amp;").replace('<', "&lt;");
        std::fs::write(
            &file,
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
                 \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>Label</key>\
                 <string>io.github.eggfine.jie</string>\n<key>ProgramArguments</key><array><string>{exe}</string></array>\n\
                 <key>RunAtLoad</key><true/>\n</dict></plist>\n"
            ),
        )?;
        Ok(())
    }

    fn after(&mut self, ms: u32, token: u32) {
        self.timers.retain(|t| t.1 != token);
        self.timers.push((Instant::now() + Duration::from_millis(ms as u64), token));
    }

    fn waker(&self) -> Box<dyn Fn() + Send> {
        Box::new(nudge)
    }

    fn reader(&mut self) -> bool {
        super::mac_reader::wanted()
    }

    fn describe(&mut self, all: Vec<super::Spoken>) {
        super::mac_reader::describe(all, |w| self.view(w).map(|(p, v)| (p, Retained::into_super(v))));
    }

    fn announce(&mut self, words: &str) {
        let win: Retained<AnyObject> = self.app.keyWindow().map_or_else(|| self.app.clone().into(), Into::into);
        super::mac_reader::announce(&win, words);
    }

    fn quit(&mut self) {
        self.quit = true;
    }
}

/// The recognition built into macOS.
pub mod ocr {
    /// Keys are read with letters of other alphabets that look the same as our own.
    fn plain(s: &str) -> String {
        const LIKE: &str = "АAВBẞBСCЕEНHІIКKМMОOРPȘSŞSТTȚTУYХXаaăaсcеeіiıiоoрpяqșsşsțtţtуyхx₽p";
        let like = |c: char| LIKE.chars().step_by(2).zip(LIKE.chars().skip(1).step_by(2)).find(|l| l.0 == c).map_or(c, |l| l.1);
        let word = |w: &str| {
            let usual = w.chars().filter(char::is_ascii_alphanumeric).count();
            let key = usual > 10 && !w.is_ascii() && w.contains(|c: char| c.is_ascii_digit());
            w.chars().map(|c| if key { like(c) } else { c }).collect::<String>()
        };
        s.split(' ').map(word).collect::<Vec<_>>().join(" ")
    }

    /// Words, and runs of four Chinese characters, with where they begin.
    fn pieces(s: &str) -> Vec<(usize, &str)> {
        let (mut out, mut from, mut n) = (Vec::new(), 0, 0);
        for (i, c) in s.char_indices() {
            n = if c as u32 >= 0x2E80 { n + 1 } else { 0 };
            if c == ' ' || n > 4 {
                out.push((from, &s[from..i]));
                from = i + (c == ' ') as usize;
                n = (c != ' ') as usize;
            }
        }
        out.push((from, &s[from..]));
        out.retain(|p| !p.1.trim().is_empty());
        out
    }

    use super::super::{Result, slices};
    use super::*;
    use jie_core::words::Row;
    use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel};

    pub fn read_text(img: &Image, k: i32, english: bool) -> Result<Vec<Row>> {
        let mut out = Vec::new();
        for (top, part) in slices(img, 4000 / k) {
            let png = NSData::with_bytes(&encode_png(&part.resized(part.w * k, part.h * k), Effort::Instant)?);
            unsafe {
                let ask = VNRecognizeTextRequest::new();
                ask.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
                ask.setUsesLanguageCorrection(true);
                // Otherwise letters lower than a 32nd of the picture are left out.
                ask.setMinimumTextHeight(0.0);
                let mut langs = match jie_core::ui::lang() {
                    Lang::Hant => ["zh-Hant", "zh-Hans", "en-US", "ja-JP", "ko-KR"],
                    Lang::Ja => ["ja-JP", "zh-Hans", "en-US", "zh-Hant", "ko-KR"],
                    _ => ["zh-Hans", "zh-Hant", "en-US", "ja-JP", "ko-KR"],
                };
                langs[..3].rotate_right(english as usize);
                let langs = langs.map(NSString::from_str);
                // Since macOS 13.
                if objc2::msg_send![&ask, respondsToSelector: objc2::sel!(setAutomaticallyDetectsLanguage:)] {
                    ask.setAutomaticallyDetectsLanguage(true);
                }
                ask.setRecognitionLanguages(&NSArray::from_retained_slice(&langs));
                let handler = VNImageRequestHandler::initWithData_options(VNImageRequestHandler::alloc(), &png, &NSDictionary::new());
                let asks: Retained<NSArray<VNRequest>> = NSArray::from_slice(&[&***ask]);
                handler.performRequests_error(&asks).map_err(|e| e.localizedDescription().to_string())?;
                for o in ask.results().iter().flat_map(|r| r.iter()) {
                    let Some(t) = o.topCandidates(1).firstObject() else { continue };
                    // Fractions of the picture, counted from the bottom.
                    let (w, h) = (part.w as f64, part.h as f64);
                    let place = |b: CGRect| {
                        rect(
                            (b.origin.x * w) as i32,
                            ((1.0 - b.origin.y - b.size.height) * h) as i32 + top,
                            (b.size.width * w) as i32,
                            (b.size.height * h) as i32,
                        )
                    };
                    let (text, all) = (plain(&t.string().to_string()), place(o.boundingBox()));
                    #[cfg(debug_assertions)]
                    eprintln!("vision {k} {english}: {:.2} {all:?} {text}", t.confidence());
                    // Word by word, and a few Chinese characters at a time.
                    let mut row: Option<Row> = None;
                    for (from, word) in pieces(&text) {
                        let units = |s: &str| s.encode_utf16().count();
                        let range = NSRange { location: units(&text[..from]), length: units(word) };
                        let r = t.boundingBoxForRange_error(range).map_or(all, |b| place(b.boundingBox()));
                        let r = rect(r.x, all.y, r.w, all.h);
                        match &mut row {
                            Some(row) => row.join(Row::word(r, word)),
                            None => row = Some(Row::word(r, word)),
                        }
                    }
                    out.extend(row);
                }
            }
        }
        Ok(out)
    }
}
