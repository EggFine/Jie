//! Turns key codes into characters under Wayland, with the keyboard library every Wayland
//! desktop already has in memory. Without it a US keyboard is assumed.

// Each function read from the library takes the type of the field it is stored in.
#![allow(clippy::missing_transmute_annotations)]

use super::linux::key_from_syms;
use jie_core::input::{Key, Mods};
use std::ffi::{CStr, c_char, c_int, c_void};

type Ptr = *mut c_void;

struct Lib {
    keymap_new: unsafe extern "C" fn(Ptr, *const c_char, c_int, c_int) -> Ptr,
    keymap_unref: unsafe extern "C" fn(Ptr),
    state_new: unsafe extern "C" fn(Ptr) -> Ptr,
    state_unref: unsafe extern "C" fn(Ptr),
    update: unsafe extern "C" fn(Ptr, u32, u32, u32, u32, u32, u32) -> c_int,
    sym: unsafe extern "C" fn(Ptr, u32) -> u32,
    utf8: unsafe extern "C" fn(Ptr, u32, *mut c_char, usize) -> c_int,
    layouts: unsafe extern "C" fn(Ptr, u32) -> u32,
    by_level: unsafe extern "C" fn(Ptr, u32, u32, u32, *mut *const u32) -> c_int,
    ctx: Ptr,
}

impl Lib {
    fn open() -> Option<Lib> {
        unsafe {
            let h = libc::dlopen(c"libxkbcommon.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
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
            let new: unsafe extern "C" fn(c_int) -> Ptr = get!(c"xkb_context_new");
            Some(Lib {
                keymap_new: get!(c"xkb_keymap_new_from_string"),
                keymap_unref: get!(c"xkb_keymap_unref"),
                state_new: get!(c"xkb_state_new"),
                state_unref: get!(c"xkb_state_unref"),
                update: get!(c"xkb_state_update_mask"),
                sym: get!(c"xkb_state_key_get_one_sym"),
                utf8: get!(c"xkb_state_key_get_utf8"),
                layouts: get!(c"xkb_keymap_num_layouts_for_key"),
                by_level: get!(c"xkb_keymap_key_get_syms_by_level"),
                ctx: new(0),
            })
        }
    }
}

pub struct Keyboard {
    lib: Option<Lib>,
    map: Ptr,
    state: Ptr,
    held: u32,
    locked: u32,
}

/// Plain and shifted characters of the keys numbered 2 to 53.
const US: &[(u32, &str, &str)] = &[
    (2, "1234567890-=", "!@#$%^&*()_+"),
    (16, "qwertyuiop[]", "QWERTYUIOP{}"),
    (30, "asdfghjkl;'`", "ASDFGHJKL:\"~"),
    (43, "\\zxcvbnm,./", "|ZXCVBNM<>?"),
    (57, " ", " "),
];

/// Keys without a character, by their kernel number, as X11 symbols.
const NAMED: &[(u32, u32)] = &[
    (1, 0xFF1B),
    (14, 0xFF08),
    (15, 0xFF09),
    (28, 0xFF0D),
    (96, 0xFF8D),
    (42, 0xFFE1),
    (54, 0xFFE2),
    (59, 0xFFBE),
    (60, 0xFFBF),
    (61, 0xFFC0),
    (62, 0xFFC1),
    (63, 0xFFC2),
    (64, 0xFFC3),
    (65, 0xFFC4),
    (66, 0xFFC5),
    (67, 0xFFC6),
    (68, 0xFFC7),
    (87, 0xFFC8),
    (88, 0xFFC9),
    (99, 0xFF61),
    (102, 0xFF50),
    (103, 0xFF52),
    (104, 0xFF55),
    (105, 0xFF51),
    (106, 0xFF53),
    (107, 0xFF57),
    (108, 0xFF54),
    (109, 0xFF56),
    (111, 0xFFFF),
];

impl Keyboard {
    pub fn new() -> Keyboard {
        Keyboard { lib: Lib::open(), map: std::ptr::null_mut(), state: std::ptr::null_mut(), held: 0, locked: 0 }
    }

    /// `text` is the description the compositor sends, with its final zero.
    pub fn set_map(&mut self, text: &[u8]) {
        let Some(l) = &self.lib else { return };
        unsafe {
            let map = (l.keymap_new)(l.ctx, text.as_ptr().cast(), 1, 0);
            if map.is_null() {
                return;
            }
            self.clear();
            let l = self.lib.as_ref().unwrap();
            self.map = map;
            self.state = (l.state_new)(map);
        }
    }

    fn clear(&mut self) {
        if let Some(l) = &self.lib
            && !self.map.is_null()
        {
            unsafe {
                (l.state_unref)(self.state);
                (l.keymap_unref)(self.map);
            }
            (self.map, self.state) = (std::ptr::null_mut(), std::ptr::null_mut());
        }
    }

    pub fn set_mods(&mut self, held: u32, latched: u32, locked: u32, group: u32) {
        (self.held, self.locked) = (held | latched, locked);
        if let Some(l) = &self.lib
            && !self.state.is_null()
        {
            unsafe { (l.update)(self.state, held, latched, locked, 0, 0, group) };
        }
    }

    pub fn mods(&self) -> Mods {
        Mods { shift: self.held & 1 != 0, ctrl: self.held & 4 != 0, alt: self.held & 8 != 0 }
    }

    pub fn meta(&self) -> bool {
        self.held & 64 != 0
    }

    /// `code` as the kernel numbers keys.
    pub fn key(&self, code: u32) -> Key {
        if let Some(l) = &self.lib
            && !self.state.is_null()
        {
            let code = code + 8;
            unsafe {
                let now = (l.sym)(self.state, code);
                // The Latin letter on the key, also under a Russian or Greek layout.
                let mut latin = None;
                for lay in 0..(l.layouts)(self.map, code) {
                    let mut syms: *const u32 = std::ptr::null();
                    if (l.by_level)(self.map, code, lay, 0, &mut syms) > 0 && (0x21..0x7F).contains(&*syms) {
                        latin = Some(*syms);
                        break;
                    }
                }
                return key_from_syms(now, latin);
            }
        }
        if let Some(n) = NAMED.iter().find(|n| n.0 == code) {
            return key_from_syms(n.1, None);
        }
        us(code, false).map_or(Key::Other, |c| key_from_syms(c as u32, Some(c as u32)))
    }

    pub fn text(&self, code: u32) -> Option<String> {
        if let Some(l) = &self.lib
            && !self.state.is_null()
        {
            let mut b = [0u8; 64];
            let n = unsafe { (l.utf8)(self.state, code + 8, b.as_mut_ptr().cast(), b.len()) };
            let t = std::str::from_utf8(b.get(..n.max(0) as usize)?).ok()?;
            return (!t.is_empty() && !t.chars().any(char::is_control)).then(|| t.to_string());
        }
        let c = us(code, self.held & 1 != 0)?;
        Some(if self.locked & 2 != 0 && c.is_ascii_alphabetic() { ((c as u8) ^ 0x20) as char } else { c }.to_string())
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        self.clear();
    }
}

fn us(code: u32, shift: bool) -> Option<char> {
    US.iter().find_map(|(first, plain, shifted)| {
        let row = if shift { shifted } else { plain };
        row.as_bytes().get(code.checked_sub(*first)? as usize).map(|b| *b as char)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_keys_without_the_library() {
        let k = Keyboard { lib: None, map: std::ptr::null_mut(), state: std::ptr::null_mut(), held: 1, locked: 0 };
        assert_eq!(k.key(1), Key::Esc);
        assert_eq!(k.key(30), Key::Char('a'));
        assert_eq!(k.text(30).as_deref(), Some("A"));
        assert_eq!(k.text(2).as_deref(), Some("!"));
        assert_eq!(k.key(61), Key::F(3));
        assert_eq!(k.text(1), None);
    }
}
