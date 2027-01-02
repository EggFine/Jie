//! Letters that join or stack (Arabic, Hindi, Thai and their like), and letters the usual
//! fonts don't have. HarfBuzz is part of every desktop: FreeType brings it along.

// Each function read from the library takes the type of the field it is stored in.
#![allow(clippy::missing_transmute_annotations)]

use super::linux::map_file;
use jie_core::canvas::Mask;
use jie_core::script;
use jie_core::text::{self, Source};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

type Ptr = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Info {
    id: u32,
    _rest: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Place {
    wide: i32,
    _high: i32,
    x: i32,
    y: i32,
    _rest: u32,
}

struct Lib {
    blob: unsafe extern "C" fn(*const c_char, c_uint, c_int, Ptr, Ptr) -> Ptr,
    face: unsafe extern "C" fn(Ptr, c_uint) -> Ptr,
    font: unsafe extern "C" fn(Ptr) -> Ptr,
    buffer: unsafe extern "C" fn() -> Ptr,
    add: unsafe extern "C" fn(Ptr, *const c_char, c_int, c_uint, c_int),
    guess: unsafe extern "C" fn(Ptr),
    shape: unsafe extern "C" fn(Ptr, Ptr, Ptr, c_uint),
    infos: unsafe extern "C" fn(Ptr, *mut c_uint) -> *const Info,
    places: unsafe extern "C" fn(Ptr, *mut c_uint) -> *const Place,
    drop: unsafe extern "C" fn(Ptr),
}

fn lib() -> Option<&'static Lib> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    LIB.get_or_init(|| unsafe {
        let h = libc::dlopen(c"libharfbuzz.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if h.is_null() {
            return None;
        }
        let f = |n: &CStr| {
            let p = libc::dlsym(h, n.as_ptr());
            (!p.is_null()).then_some(p)
        };
        macro_rules! get {
            ($n:expr) => {
                std::mem::transmute(f($n)?)
            };
        }
        Some(Lib {
            blob: get!(c"hb_blob_create"),
            face: get!(c"hb_face_create"),
            font: get!(c"hb_font_create"),
            buffer: get!(c"hb_buffer_create"),
            add: get!(c"hb_buffer_add_utf8"),
            guess: get!(c"hb_buffer_guess_segment_properties"),
            shape: get!(c"hb_shape"),
            infos: get!(c"hb_buffer_get_glyph_infos"),
            places: get!(c"hb_buffer_get_glyph_positions"),
            drop: get!(c"hb_buffer_destroy"),
        })
    })
    .as_ref()
}

/// A font that has this letter, as fontconfig would pick it. It goes by the language first,
/// since any font with just the one letter will do for it otherwise.
pub fn more(c: char) -> Option<Source> {
    let lang = match c as u32 {
        0x0590..=0x05FF => "he",
        0x0600..=0x06FF => "ar",
        0x0900..=0x097F => "hi",
        0x0980..=0x09FF => "bn",
        0x0B80..=0x0BFF => "ta",
        0x0C00..=0x0C7F => "te",
        0x0E00..=0x0E7F => "th",
        0x0E80..=0x0EFF => "lo",
        0x1000..=0x109F => "my",
        0x1780..=0x17FF => "km",
        0x0400..=0x04FF => "uk",
        _ => "",
    };
    let by_language = (!lang.is_empty()).then(|| picked(&format!("sans-serif:lang={lang}"), c)).flatten();
    by_language.or_else(|| picked(&format!("sans-serif:outline=true:charset={:x}", c as u32), c))
}

fn picked(ask: &str, c: char) -> Option<Source> {
    // In a Chinese session the desktop puts Chinese fonts first, whatever the language.
    let o = Command::new("fc-match")
        .env("LC_ALL", "C")
        .args(["-f", "%{file}\n%{index}", ask])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let s = String::from_utf8(o.stdout).ok()?;
    let (file, index) = s.split_once('\n')?;
    let font = (map_file(file)?, index.trim().parse::<u32>().unwrap_or(0) & 0xFFFF);
    text::has(font, c).then_some(font)
}

pub fn shape(word: &str, px: f32) -> Option<(Mask, f32)> {
    thread_local! {
        /// One font for each script, kept for good.
        static FONTS: RefCell<HashMap<u32, Option<(Source, Ptr)>>> = RefCell::default();
    }
    let l = lib()?;
    let first = word.chars().next()?;
    let (source, font) = FONTS.with_borrow_mut(|all| {
        *all.entry(script::joined(first)?).or_insert_with(|| {
            let s = more(first)?;
            unsafe {
                let blob = (l.blob)(s.0.as_ptr().cast(), s.0.len() as c_uint, 1, std::ptr::null_mut(), std::ptr::null_mut());
                Some((s, (l.font)((l.face)(blob, s.1))))
            }
        })
    })?;
    let mut letters = Vec::new();
    let mut x = 0;
    unsafe {
        let b = (l.buffer)();
        (l.add)(b, word.as_ptr().cast(), word.len() as c_int, 0, word.len() as c_int);
        (l.guess)(b);
        (l.shape)(font, b, std::ptr::null_mut(), 0);
        let mut n = 0;
        let infos = (l.infos)(b, &mut n);
        let places = (l.places)(b, &mut n);
        for i in 0..n as usize {
            let (g, p) = (*infos.add(i), *places.add(i));
            letters.push((g.id as u16, (x + p.x) as f32, p.y as f32));
            x += p.wide;
        }
        (l.drop)(b);
    }
    // A letter the font doesn't have: better the plain way, which looks in all of them.
    if letters.iter().any(|g| g.0 == 0) {
        return None;
    }
    Some((text::outlined(source, &letters, px)?, x as f32 * px / text::units(source)))
}
