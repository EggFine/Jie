//! Recording on Linux: the screen by way of the desktop, sound by way of PulseAudio or
//! PipeWire, and encoders of our own, because systems come without.

use super::on_wayland;
use crate::platform::{Hands, Result, Spec, ffmpeg, wayland, x11};
use jie_core::geom::Rect;
use jie_film::cut::{Pack, Play, Rate, Show, SoftPack, SoftShow};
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
    if hevc { ffmpeg::pack((w, h), fps, rate) } else { Ok(Box::new(SoftPack::new(w, h, rate))) }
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
type Late = unsafe extern "C" fn(*mut c_void, *mut c_int) -> u64;

/// What the computer plays, or the microphone.
pub fn ear(mic: bool) -> Result<Receiver<Heard>> {
    unsafe {
        let lib = libc::dlopen(c"libpulse-simple.so.0".as_ptr(), libc::RTLD_NOW);
        if lib.is_null() {
            return Err(jie_core::ui::tr("录声音要先装 libpulse", "Install libpulse to record sound").into());
        }
        let find = |name: &CStr| {
            let p = libc::dlsym(lib, name.as_ptr());
            (!p.is_null()).then_some(p).ok_or("libpulse lacks a part")
        };
        let open: Open = std::mem::transmute(find(c"pa_simple_new")?);
        let read: Read = std::mem::transmute(find(c"pa_simple_read")?);
        let late: Late = std::mem::transmute(find(c"pa_simple_get_latency")?);
        const PART: usize = RATE as usize / 100;
        let kind = Kind { format: 3, rate: RATE, channels: 2 };
        let sizes = Sizes { most: u32::MAX, target: u32::MAX, before: u32::MAX, least: u32::MAX, part: PART as u32 * 4 };
        let from = if mic { c"@DEFAULT_SOURCE@" } else { c"@DEFAULT_MONITOR@" };
        let mut err = 0;
        let s = open(std::ptr::null(), c"Jie".as_ptr(), 2, from.as_ptr(), c"Recording".as_ptr(), &kind, std::ptr::null(), &sizes, &mut err);
        if s.is_null() {
            return Err(if mic {
                jie_core::ui::tr("找不到麦克风", "No microphone found").into()
            } else {
                jie_core::ui::tr("听不到电脑的声音", "The sound of the computer cannot be heard").into()
            });
        }
        let s = s as usize;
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
