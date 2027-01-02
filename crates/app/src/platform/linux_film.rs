//! Recording on Linux: the screen by way of the desktop, sound by way of PulseAudio or
//! PipeWire, and encoders of our own, because systems come without.

use super::on_wayland;
use crate::platform::{Hands, Lens, Result, Spec, ffmpeg, v4l, wayland, x11};
use jie_core::geom::Rect;
use jie_film::cut::{Pack, Play, Rate, Show, SoftPack, SoftShow, Speaker};
use jie_film::h264::Encoder;
use jie_film::mp4::{Codec, Track};
use jie_film::nal;
use jie_film::take::{Eye, Heard, Kept, Lossless, Press, RATE, TICKS};
use jie_film::yuv::Planes;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// Pixels of an area of the screen, with the pointer if it is wanted.
pub trait Camera {
    fn shoot(&mut self, into: &mut Vec<u32>) -> Result<()>;
    fn follow(&mut self, x: i32, y: i32);
}

struct Soft {
    from: Box<dyn Camera>,
    w: usize,
    h: usize,
    old: Vec<u32>,
    now: Vec<u32>,
    enc: Encoder,
    setup: Option<Vec<u8>>,
}

impl Eye for Soft {
    fn look(&mut self, until: Instant) -> Result<bool> {
        std::thread::sleep(until.saturating_duration_since(Instant::now()));
        std::mem::swap(&mut self.old, &mut self.now);
        self.from.shoot(&mut self.now)?;
        if self.now.len() != self.w * self.h {
            return Err("the screen sent too few pixels".into());
        }
        Ok(self.now != self.old)
    }

    fn keep(&mut self, at: u64, key: bool, out: &mut Vec<Kept>) -> Result<()> {
        let mut p = Planes::new(self.w.next_multiple_of(16), self.h.next_multiple_of(16));
        p.fill(&self.now, self.w, self.h);
        let (d, key) = self.enc.encode(p, key);
        if self.setup.is_none() {
            self.setup = nal::avc_setup(&d);
        }
        out.push(Kept { at, key, data: nal::packed(&d, false) });
        Ok(())
    }

    fn rest(&mut self, _: &mut Vec<Kept>) -> Result<()> {
        Ok(())
    }

    fn track(&self) -> Option<Track> {
        let setup = self.setup.clone()?;
        Some(Track { codec: Codec::H264, setup, rate: TICKS, size: (self.w as u32, self.h as u32), name: "Picture" })
    }

    fn follow(&mut self, x: i32, y: i32) {
        self.from.follow(x, y);
    }
}

pub fn eye(s: &Spec, r: Rect) -> Result<Box<dyn Eye>> {
    let from: Box<dyn Camera> = if on_wayland() { Box::new(wayland::watch(r, s.pointer)?) } else { Box::new(x11::watch(r, s.pointer)?) };
    let (w, h) = (r.w as usize, r.h as usize);
    Ok(Box::new(Soft { from, w, h, old: Vec::new(), now: Vec::new(), enc: Encoder::new(w, h, 20), setup: None }))
}

pub fn press() -> Result<Box<dyn Press>> {
    Ok(Box::new(Lossless::new()))
}

pub fn show(t: &Track) -> Result<Box<dyn Show>> {
    if t.codec != Codec::H264 {
        return Err(jie_core::ui::tr("Linux 上还剪不了这种视频", "Such a film cannot be cut on Linux yet").into());
    }
    Ok(Box::new(SoftShow::new(t)))
}

pub fn pack((w, h): (usize, usize), fps: u32, hevc: bool, rate: Rate) -> Result<Box<dyn Pack>> {
    if !hevc {
        return Ok(Box::new(SoftPack::new(w, h, rate)));
    }
    if !ffmpeg::has_hevc() {
        return Err(jie_core::ui::tr("要先装 ffmpeg", "Install ffmpeg first").into());
    }
    ffmpeg::pack((w, h), fps, rate)
}

pub fn lens() -> Result<Box<dyn Lens>> {
    v4l::lens()
}

pub fn play() -> Result<Box<dyn Play>> {
    ffmpeg::play()
}

/// Sound that every player knows, if it can be had.
pub fn press_known() -> Result<Box<dyn Press>> {
    if ffmpeg::has_aac() { ffmpeg::press() } else { press() }
}

// ---- sound ------------------------------------------------------------------------------

#[repr(C)]
struct Kind {
    format: c_int,
    rate: u32,
    channels: u8,
}

/// Sizes of the buffers in bytes; all ones leaves it to the server.
#[repr(C)]
struct Sizes {
    most: u32,
    target: u32,
    before: u32,
    least: u32,
    part: u32,
}

type Open = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    c_int,
    *const c_char,
    *const c_char,
    *const Kind,
    *const c_void,
    *const Sizes,
    *mut c_int,
) -> *mut c_void;
type Read = unsafe extern "C" fn(*mut c_void, *mut c_void, usize, *mut c_int) -> c_int;
type Write = unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int;
type Late = unsafe extern "C" fn(*mut c_void, *mut c_int) -> u64;

/// A connection to PulseAudio, or to PipeWire, which speaks the same.
struct Pulse {
    s: *mut c_void,
    lib: *mut c_void,
}

impl Pulse {
    /// The way is 1 for playing and 2 for recording.
    fn open(way: c_int, where_: &CStr, what: &CStr, sizes: Sizes) -> Result<Option<Pulse>> {
        unsafe {
            let lib = libc::dlopen(c"libpulse-simple.so.0".as_ptr(), libc::RTLD_NOW);
            if lib.is_null() {
                return Err(jie_core::ui::tr("声音要先装 libpulse", "Install libpulse for sound").into());
            }
            let mut p = Pulse { s: std::ptr::null_mut(), lib };
            let open: Open = std::mem::transmute(p.part(c"pa_simple_new")?);
            let kind = Kind { format: 3, rate: RATE, channels: 2 };
            let place = if way == 1 { std::ptr::null() } else { where_.as_ptr() };
            p.s = open(std::ptr::null(), c"Jie".as_ptr(), way, place, what.as_ptr(), &kind, std::ptr::null(), &sizes, &mut 0);
            Ok((!p.s.is_null()).then_some(p))
        }
    }

    unsafe fn part(&self, name: &CStr) -> Result<*mut c_void> {
        let p = unsafe { libc::dlsym(self.lib, name.as_ptr()) };
        (!p.is_null()).then_some(p).ok_or_else(|| "libpulse lacks a part".into())
    }

    /// Milliseconds between here and the ear, or the mouth.
    fn late(&self, late: Late) -> u64 {
        unsafe { late(self.s, &mut 0).min(2_000_000) / 1000 }
    }
}

struct Loud(Pulse, Write, Late);

pub fn speaker() -> Result<Box<dyn Speaker>> {
    // A tenth of a second waits at most.
    let sizes = Sizes { most: u32::MAX, target: RATE * 4 / 10, before: u32::MAX, least: u32::MAX, part: u32::MAX };
    let p = Pulse::open(1, c"", c"Playing", sizes)?.ok_or("no loudspeaker")?;
    unsafe {
        let write = std::mem::transmute::<*mut c_void, Write>(p.part(c"pa_simple_write")?);
        let late = std::mem::transmute::<*mut c_void, Late>(p.part(c"pa_simple_get_latency")?);
        Ok(Box::new(Loud(p, write, late)))
    }
}

impl Speaker for Loud {
    fn say(&mut self, s: &[i16]) -> Result<()> {
        let r = unsafe { (self.1)(self.0.s, s.as_ptr().cast(), s.len() * 2, &mut 0) };
        if r < 0 { Err("the loudspeaker went away".into()) } else { Ok(()) }
    }

    fn late(&mut self) -> u64 {
        self.0.late(self.2)
    }
}

/// What the computer plays, or the microphone.
pub fn ear(mic: bool) -> Result<Receiver<Heard>> {
    const PART: usize = RATE as usize / 100;
    let sizes = Sizes { most: u32::MAX, target: u32::MAX, before: u32::MAX, least: u32::MAX, part: PART as u32 * 4 };
    let from = if mic { c"@DEFAULT_SOURCE@" } else { c"@DEFAULT_MONITOR@" };
    let missing = || {
        if mic {
            jie_core::ui::tr("找不到麦克风", "No microphone found")
        } else {
            jie_core::ui::tr("听不到电脑的声音", "The sound of the computer cannot be heard")
        }
    };
    let p = Pulse::open(2, from, c"Recording", sizes)?.ok_or_else(missing)?;
    unsafe {
        let read: Read = std::mem::transmute(p.part(c"pa_simple_read")?);
        let late: Late = std::mem::transmute(p.part(c"pa_simple_get_latency")?);
        let s = p.s as usize;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            loop {
                let mut sound = vec![0i16; PART * 2];
                let mut err = 0;
                if read(s as *mut c_void, sound.as_mut_ptr().cast(), PART * 4, &mut err) < 0 {
                    return;
                }
                let behind = Duration::from_micros(late(s as *mut c_void, &mut err).min(2_000_000)) + Duration::from_millis(10);
                let when = Instant::now().checked_sub(behind).unwrap_or_else(Instant::now);
                if tx.send(Heard { when, sound }).is_err() {
                    return;
                }
            }
        });
        Ok(rx)
    }
}

/// Mouse and keyboard, for those who watch the film.
pub fn hands() -> Result<Box<dyn Hands>> {
    if on_wayland() {
        return Err(jie_core::ui::tr(
            "这个桌面不让软件看见别处的按键和点击",
            "This desktop does not let programs see keys and clicks made elsewhere",
        )
        .into());
    }
    Ok(Box::new(x11::hands()?))
}

#[cfg(test)]
mod tests {
    use crate::platform::film_tests::*;

    #[test]
    fn pictures_there_and_back() {
        pictures(false);
    }

    #[test]
    fn hevc_there_and_back() {
        if super::ffmpeg::has_hevc() {
            pictures(true);
        }
    }

    #[test]
    fn sound_there_and_back() {
        if super::ffmpeg::has_aac() {
            sound();
        }
    }
}
