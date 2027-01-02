//! The screen as the desktop streams it, where it lets nobody look by himself: it asks the
//! person, and sends the pictures through PipeWire.

use crate::platform::Result;
use crate::platform::dbus::{self, Cast};
use crate::platform::linux::film::Camera;
use crate::store;
use jie_core::canvas::Canvas;
use jie_core::geom::{Point, Rect, pt};
use jie_core::image::Image;
use jie_core::ui::tr;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};
use std::ptr::null_mut;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

type Ptr = *mut c_void;

/// Notes of PipeWire are lists of numbers: sizes, kinds and values, each thing filled up to
/// eight bytes.
#[derive(Default)]
struct Pod(Vec<u32>);

const ID: u32 = 3;
const INT: u32 = 4;
const RECTANGLE: u32 = 10;
const FRACTION: u32 = 11;

impl Pod {
    /// What `id` is to be: a table of this kind, of keys and values.
    fn new(kind: u32, id: u32) -> Pod {
        Pod(vec![8, 15, kind, id])
    }

    /// One value, or a choice: the first is the one liked best. 1 is a range, 3 a list, 4 a
    /// set of flags.
    fn with(mut self, key: u32, kind: u32, choice: u32, values: &[u32]) -> Pod {
        let one = if matches!(kind, RECTANGLE | FRACTION) { 8 } else { 4 };
        self.0.extend([key, 0]);
        if choice == 0 {
            self.0.extend([one, kind]);
        } else {
            self.0.extend([16 + values.len() as u32 * 4, 19, choice, 0, one, kind]);
        }
        self.0.extend(values);
        if self.0.len() % 2 == 1 {
            self.0.push(0);
        }
        self.0[0] = self.0.len() as u32 * 4 - 8;
        self
    }
}

/// The value of a key in such a table, if it is a plain one.
unsafe fn value(pod: *const u32, key: u32) -> Option<(u32, u32)> {
    unsafe {
        if pod.is_null() || *pod.add(1) != 15 {
            return None;
        }
        let end = *pod as usize / 4 + 2;
        let mut i = 4;
        while i + 4 < end {
            let size = *pod.add(i + 2) as usize;
            // A choice with one thing left in it counts as that.
            let at = if *pod.add(i + 3) == 19 { i + 8 } else { i + 4 };
            if *pod.add(i) == key {
                return (at < end).then(|| (*pod.add(at), if at + 1 < end { *pod.add(at + 1) } else { 0 }));
            }
            i += 4 + size.next_multiple_of(8) / 4;
        }
        None
    }
}

const FORMAT: u32 = 0x40003;
const BUFFERS: u32 = 0x40004;
const META: u32 = 0x40005;

/// Plain pixels in memory, in an order that is understood here.
fn wanted() -> Pod {
    Pod::new(FORMAT, 3)
        .with(1, ID, 0, &[2])
        .with(2, ID, 0, &[1])
        .with(0x20001, ID, 3, &[8, 8, 12, 7, 11])
        .with(0x20003, RECTANGLE, 1, &[1920, 1080, 1, 1, 16384, 16384])
        .with(0x20004, FRACTION, 1, &[60, 1, 0, 1, 1000, 1])
}

// ---- what PipeWire hands over -----------------------------------------------------------------

#[repr(C)]
struct Events {
    version: u32,
    destroy: Option<unsafe extern "C" fn(Ptr)>,
    state: Option<unsafe extern "C" fn(Ptr, c_int, c_int, *const c_char)>,
    control: Option<unsafe extern "C" fn(Ptr)>,
    io: Option<unsafe extern "C" fn(Ptr)>,
    param: Option<unsafe extern "C" fn(Ptr, u32, *const u32)>,
    add: Option<unsafe extern "C" fn(Ptr)>,
    remove: Option<unsafe extern "C" fn(Ptr)>,
    process: Option<unsafe extern "C" fn(Ptr)>,
    rest: [Option<unsafe extern "C" fn(Ptr)>; 3],
}

#[repr(C)]
struct Handed {
    buffer: *const Buffer,
}

#[repr(C)]
struct Meta {
    kind: u32,
    size: u32,
    data: *const u8,
}

#[repr(C)]
struct Buffer {
    metas: u32,
    datas: u32,
    meta: *const Meta,
    data: *const Data,
}

#[repr(C)]
struct Data {
    kind: u32,
    flags: u32,
    fd: i64,
    offset: u32,
    size: u32,
    data: *const u8,
    chunk: *const Chunk,
}

#[repr(C)]
struct Chunk {
    offset: u32,
    size: u32,
    stride: i32,
    flags: i32,
}

type New = unsafe extern "C" fn(Ptr, Ptr, usize) -> Ptr;

#[derive(Clone, Copy)]
struct Lib {
    take: unsafe extern "C" fn(Ptr) -> *mut Handed,
    give: unsafe extern "C" fn(Ptr, *mut Handed) -> c_int,
    update: unsafe extern "C" fn(Ptr, *const *const u32, u32) -> c_int,
}

#[derive(Default)]
struct Seen {
    /// The whole screen, or what of it is wanted.
    size: (i32, i32),
    area: Rect,
    px: Vec<u32>,
    fresh: bool,
    hand: Hand,
    lost: Option<String>,
}

/// The pointer, where it comes beside the pictures.
#[derive(Default)]
struct Hand {
    at: Option<Point>,
    /// The point of it that points.
    tip: Point,
    look: Option<Image>,
}

type Shared = Arc<(Mutex<Seen>, Condvar)>;

struct Me {
    lib: Lib,
    stream: Ptr,
    seen: Shared,
    /// Size, and whether red comes first.
    kind: (i32, i32, bool),
}

unsafe extern "C" fn state(me: Ptr, _: c_int, now: c_int, why: *const c_char) {
    // -1 is a mistake, 0 is the end: somebody has stopped it in the desktop.
    if now <= 0 {
        let me = unsafe { &*me.cast::<Me>() };
        let why = if why.is_null() { String::new() } else { unsafe { CStr::from_ptr(why) }.to_string_lossy().into_owned() };
        me.seen.0.lock().unwrap().lost = Some(why);
        me.seen.1.notify_all();
    }
}

unsafe extern "C" fn param(me: Ptr, id: u32, pod: *const u32) {
    if id != 4 || pod.is_null() {
        return;
    }
    unsafe {
        let me = &mut *me.cast::<Me>();
        let (Some((w, h)), Some((kind, _))) = (value(pod, 0x20003), value(pod, 0x20001)) else { return };
        me.kind = (w as i32, h as i32, matches!(kind, 7 | 11));
        // In memory that can be read: nothing that lives on the graphics card.
        let p = Pod::new(BUFFERS, 5).with(6, INT, 4, &[1 << 1 | 1 << 2]);
        // And the pointer, with room for a large one.
        let room = |side: u32| 48 + side * side * 4;
        let q = Pod::new(META, 6).with(1, ID, 0, &[5]).with(2, INT, 1, &[room(64), room(1), room(1024)]);
        (me.lib.update)(me.stream, [p.0.as_ptr(), q.0.as_ptr()].as_ptr(), 2);
    }
}

unsafe extern "C" fn process(me: Ptr) {
    unsafe {
        let me = &mut *me.cast::<Me>();
        let mut last: *mut Handed = null_mut();
        loop {
            let b = (me.lib.take)(me.stream);
            if b.is_null() {
                break;
            }
            if !last.is_null() {
                // A new look of the pointer is told only once.
                me.point(&*(*last).buffer);
                (me.lib.give)(me.stream, last);
            }
            last = b;
        }
        if last.is_null() {
            return;
        }
        me.point(&*(*last).buffer);
        me.keep(&*(*last).buffer);
        (me.lib.give)(me.stream, last);
    }
}

impl Me {
    unsafe fn point(&mut self, b: &Buffer) {
        unsafe {
            let all = if b.meta.is_null() { &[][..] } else { std::slice::from_raw_parts(b.meta, b.metas as usize) };
            let Some(m) = all.iter().find(|m| m.kind == 5 && m.size >= 28 && !m.data.is_null()) else { return };
            let n = |i: usize| m.data.cast::<i32>().add(i).read_unaligned();
            let mut s = self.seen.0.lock().unwrap();
            if n(0) == 0 {
                return s.hand.at = None;
            }
            (s.hand.at, s.hand.tip) = (Some(pt(n(2), n(3))), pt(n(4), n(5)));
            let at = n(6) as usize;
            if at < 28 || at + 20 > m.size as usize {
                return;
            }
            let k = |i: usize| n(at / 4 + i);
            let (kind, w, h, stride, from) = (k(0), k(1), k(2), k(3) as usize, at + k(4) as usize);
            if w < 1 || h < 1 || w > 1024 || h > 1024 || stride < w as usize * 4 || from + stride * h as usize > m.size as usize {
                // Hidden, as while somebody types.
                return s.hand.look = None;
            }
            let mut px = Vec::with_capacity((w * h) as usize);
            for y in 0..h as usize {
                let row = std::slice::from_raw_parts(m.data.add(from + y * stride), w as usize * 4);
                let order = |c: &[u8; 4]| match kind {
                    11 => [c[2], c[1], c[0], c[3]],
                    13 => [c[3], c[2], c[1], c[0]],
                    14 => [c[1], c[2], c[3], c[0]],
                    _ => *c,
                };
                px.extend(row.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(order(c))));
            }
            s.hand.look = Some(Image { w, h, px });
        }
    }

    unsafe fn keep(&mut self, b: &Buffer) {
        let (w, h, red_first) = self.kind;
        if b.datas == 0 || b.data.is_null() {
            return;
        }
        let (d, c) = unsafe { (&*b.data, &*(*b.data).chunk) };
        // Without bytes only the pointer has moved; 1 says that they are broken.
        if d.data.is_null() || c.size == 0 || c.flags & 1 != 0 || w < 1 || h < 1 {
            return;
        }
        let stride = if c.stride > 0 { c.stride as usize } else { w as usize * 4 };
        let at = c.offset as usize % (d.size as usize).max(1);
        if at + stride * (h as usize - 1) + w as usize * 4 > d.size as usize {
            return;
        }
        let mut s = self.seen.0.lock().unwrap();
        s.size = (w, h);
        let whole = Rect { x: 0, y: 0, w, h };
        let r = if s.area.is_empty() { whole } else { s.area.intersect(&whole) };
        s.px.clear();
        for y in r.y..r.bottom() {
            let row = unsafe { std::slice::from_raw_parts(d.data.add(at + y as usize * stride + r.x as usize * 4), r.w as usize * 4) };
            let order = |c: &[u8; 4]| if red_first { [c[2], c[1], c[0], 255] } else { [c[0], c[1], c[2], 255] };
            s.px.extend(row.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(order(c))));
        }
        s.fresh = true;
        self.seen.1.notify_all();
    }
}

/// Listen to a stream until the process ends.
fn listen(way: OwnedFd, node: u32, seen: Shared) -> Result<()> {
    unsafe {
        let lib = libc::dlopen(c"libpipewire-0.3.so.0".as_ptr(), libc::RTLD_NOW);
        if lib.is_null() {
            return Err(tr("要先装 PipeWire 才能在这个桌面上录屏", "Install PipeWire to record on this desktop").into());
        }
        macro_rules! get {
            ($name:literal, $t:ty) => {{
                let p = libc::dlsym(lib, $name.as_ptr());
                if p.is_null() {
                    return Err("PipeWire is too old".into());
                }
                std::mem::transmute::<Ptr, $t>(p)
            }};
        }
        let init = get!(c"pw_init", unsafe extern "C" fn(Ptr, Ptr));
        let new_loop = get!(c"pw_main_loop_new", unsafe extern "C" fn(Ptr) -> Ptr);
        let inner = get!(c"pw_main_loop_get_loop", unsafe extern "C" fn(Ptr) -> Ptr);
        let run = get!(c"pw_main_loop_run", unsafe extern "C" fn(Ptr) -> c_int);
        let context = get!(c"pw_context_new", New);
        let connect = get!(c"pw_context_connect_fd", unsafe extern "C" fn(Ptr, c_int, Ptr, usize) -> Ptr);
        let stream = get!(c"pw_stream_new", unsafe extern "C" fn(Ptr, *const c_char, Ptr) -> Ptr);
        let hear = get!(c"pw_stream_add_listener", unsafe extern "C" fn(Ptr, Ptr, *const Events, Ptr));
        let begin = get!(c"pw_stream_connect", unsafe extern "C" fn(Ptr, c_int, u32, c_int, *const *const u32, u32) -> c_int);
        let lib = Lib {
            take: get!(c"pw_stream_dequeue_buffer", unsafe extern "C" fn(Ptr) -> *mut Handed),
            give: get!(c"pw_stream_queue_buffer", unsafe extern "C" fn(Ptr, *mut Handed) -> c_int),
            update: get!(c"pw_stream_update_params", unsafe extern "C" fn(Ptr, *const *const u32, u32) -> c_int),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let fd = way.into_raw_fd();
        std::thread::spawn(move || {
            init(null_mut(), null_mut());
            let main = new_loop(null_mut());
            let go = || -> Option<()> {
                let some = |p: Ptr| (!p.is_null()).then_some(p);
                let c = some(context(inner(some(main)?), null_mut(), 0))?;
                let core = some(connect(c, fd, null_mut(), 0))?;
                let s = some(stream(core, c"Jie".as_ptr(), null_mut()))?;
                // These stay until the process ends, with the thread that uses them.
                let me = Box::into_raw(Box::new(Me { lib, stream: s, seen, kind: (0, 0, false) }));
                let hook = Box::into_raw(Box::new([0usize; 8]));
                let events = Events {
                    version: 2,
                    destroy: None,
                    state: Some(state),
                    control: None,
                    io: None,
                    param: Some(param),
                    add: None,
                    remove: None,
                    process: Some(process),
                    rest: [None; 3],
                };
                hear(s, hook.cast(), Box::into_raw(Box::new(events)), me.cast());
                let p = wanted();
                // Connect by yourself (1), and put the memory where it can be read (4).
                (begin(s, 0, node, 1 | 4, &p.0.as_ptr(), 1) >= 0).then_some(())
            };
            let ok = go().is_some();
            let _ = tx.send(ok);
            if ok {
                run(main);
            }
        });
        if rx.recv().unwrap_or(false) { Ok(()) } else { Err("PipeWire does not answer".into()) }
    }
}

// ---- the camera ----------------------------------------------------------------------------------

pub struct Watch {
    seen: Shared,
    /// Where the area lies on the screen, in its pixels.
    area: Rect,
    /// Where that screen lies among all.
    out: Rect,
    px: Vec<u32>,
    /// Draw the pointer, which comes by itself.
    pointer: bool,
    told: Option<Point>,
    _cast: Cast,
}

/// `outs` are the screens: where they are in the desktop's units, and in pixels.
pub fn watch(r: Rect, pointer: bool, outs: &[((i32, i32), Rect)]) -> Result<Watch> {
    let file = store::data_dir().join("screen");
    let mut token = std::fs::read_to_string(&file).unwrap_or_default().trim().to_string();
    let old = token.clone();
    let mut cast = dbus::cast(pointer, &mut token)?;
    if token != old {
        let _ = std::fs::create_dir_all(store::data_dir()).and_then(|_| std::fs::write(&file, &token));
    }
    let seen = Shared::default();
    let way = std::mem::replace(&mut cast.way, unsafe { OwnedFd::from_raw_fd(libc::dup(0)) });
    listen(way, cast.node, seen.clone())?;
    // The first picture tells how large the screen is.
    let (size, lost) = {
        let (s, _) = seen.1.wait_timeout_while(seen.0.lock().unwrap(), Duration::from_secs(8), |s| !s.fresh && s.lost.is_none()).unwrap();
        (s.size, s.lost.clone())
    };
    if size.0 == 0 {
        return Err(lost.filter(|l| !l.is_empty()).unwrap_or_else(|| tr("桌面没有送来画面", "The desktop sends no picture").into()).into());
    }
    let out = match cast.at.and_then(|at| outs.iter().find(|o| o.0 == at)).or(outs.first().filter(|_| outs.len() == 1)) {
        Some(o) => o.1,
        // Not every desktop says which screen it is: take the one of the same size.
        None => outs.iter().map(|o| o.1).find(|o| (o.w, o.h) == size).ok_or("which screen is this?")?,
    };
    if !out.contains(r.center()) {
        let _ = std::fs::remove_file(&file);
        return Err(tr("要录的地方在另一块屏幕上，再录一次，选那一块", "The area is on another screen: record again and choose that one").into());
    }
    if (out.w, out.h) != size {
        return Err(tr("桌面送来的画面大小不对", "The desktop sends another size").into());
    }
    let area = r.offset(-out.x, -out.y);
    let mut s = seen.0.lock().unwrap();
    // What there is already is the whole screen: cut the area out of it.
    let px = (area.y..area.bottom()).flat_map(|y| s.px[(y * size.0 + area.x) as usize..][..area.w as usize].to_vec()).collect();
    (s.area, s.px) = (area, Vec::new());
    s.fresh = false;
    drop(s);
    Ok(Watch { seen, area, out, px, pointer: pointer && cast.loose, told: None, _cast: cast })
}

impl Camera for Watch {
    fn shoot(&mut self, into: &mut Vec<u32>) -> Result<()> {
        let mut s = self.seen.0.lock().unwrap();
        if s.lost.is_some() {
            return Err(tr("桌面停了录屏", "The desktop stopped the recording").into());
        }
        if s.fresh && s.px.len() == (self.area.w * self.area.h) as usize {
            self.px.clone_from(&s.px);
            s.fresh = false;
        }
        into.clone_from(&self.px);
        if let Some(at) = s.hand.at {
            if self.told != Some(at) {
                self.told = Some(at);
                // Whoever draws rings at clicks can learn it from nobody else here.
                println!("hand {} {}", at.x + self.out.x, at.y + self.out.y);
            }
            if let (true, Some(look)) = (self.pointer, &s.hand.look) {
                let r = Rect { x: 0, y: 0, ..self.area };
                Canvas::new(into, r.w as usize, r).blend(look, at - s.hand.tip - pt(self.area.x, self.area.y), 255);
            }
        }
        Ok(())
    }

    fn follow(&mut self, x: i32, y: i32) {
        let x = (x - self.out.x).clamp(0, (self.out.w - self.area.w).max(0));
        let y = (y - self.out.y).clamp(0, (self.out.h - self.area.h).max(0));
        (self.area.x, self.area.y) = (x, y);
        self.seen.0.lock().unwrap().area = self.area;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes() {
        let p = wanted();
        assert_eq!(p.0.len() * 4, p.0[0] as usize + 8);
        unsafe {
            assert_eq!(value(p.0.as_ptr(), 1).unwrap().0, 2);
            assert_eq!(value(p.0.as_ptr(), 0x20001).unwrap().0, 8);
            assert_eq!(value(p.0.as_ptr(), 0x20003), Some((1920, 1080)));
            assert_eq!(value(p.0.as_ptr(), 0x20004), Some((60, 1)));
            assert_eq!(value(p.0.as_ptr(), 9), None);
        }
    }
}
