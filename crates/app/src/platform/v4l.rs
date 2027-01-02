//! Cameras on Linux, as the kernel offers them (Video4Linux).

use crate::platform::{Lens, Result};
use jie_core::image::Image;
use jie_core::ui::tr;
use std::ffi::{c_ulong, c_void};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

const QUERYCAP: c_ulong = 0x8068_5600;
const ENUM_FMT: c_ulong = 0xC040_5602;
const S_FMT: c_ulong = 0xC0D0_5605;
const S_PARM: c_ulong = 0xC0CC_5616;
const REQBUFS: c_ulong = 0xC014_5608;
const QUERYBUF: c_ulong = 0xC058_5609;
const QBUF: c_ulong = 0xC058_560F;
const DQBUF: c_ulong = 0xC058_5611;
const STREAMON: c_ulong = 0x4004_5612;
/// Pictures come in, through memory that is shared.
const CAPTURE: u32 = 1;
const MMAP: u32 = 1;

/// The ways to write colours down that are understood here, the best first.
const KINDS: [&[u8; 4]; 9] = [b"YUYV", b"UYVY", b"NV12", b"NV21", b"YU12", b"YV12", b"BGR4", b"RGB3", b"BGR3"];

/// What the kernel reads and writes: a record of numbers, whose places are fixed.
#[repr(C, align(8))]
struct Record<const N: usize>([u32; N]);

impl<const N: usize> Record<N> {
    fn new(set: &[(usize, u32)]) -> Record<N> {
        let mut r = Record([0; N]);
        set.iter().for_each(|(i, v)| r.0[*i] = *v);
        r
    }

    fn ask(&mut self, f: &File, what: c_ulong) -> std::io::Result<()> {
        loop {
            if unsafe { libc::ioctl(f.as_raw_fd(), what as _, self.0.as_mut_ptr()) } >= 0 {
                return Ok(());
            }
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }
}

struct Cam {
    f: File,
    kind: [u8; 4],
    w: usize,
    h: usize,
    /// Bytes from one row to the next.
    step: usize,
    rooms: Vec<(*mut c_void, usize)>,
}

fn buffer(i: u32) -> Record<22> {
    Record::new(&[(0, i), (1, CAPTURE), (15, MMAP)])
}

fn open(n: u32) -> Result<Option<Cam>> {
    let Ok(f) = File::options().read(true).write(true).custom_flags(libc::O_CLOEXEC | libc::O_NONBLOCK).open(format!("/dev/video{n}")) else {
        return Ok(None);
    };
    let mut r = Record::<26>::new(&[]);
    if r.ask(&f, QUERYCAP).is_err() {
        return Ok(None);
    }
    let able = if r.0[21] >> 31 == 1 { r.0[22] } else { r.0[21] };
    if able & 1 == 0 || able & 0x0400_0000 == 0 {
        return Ok(None);
    }
    let mut there = Vec::new();
    for i in 0..64 {
        let mut r = Record::<16>::new(&[(0, i), (1, CAPTURE)]);
        if r.ask(&f, ENUM_FMT).is_err() {
            break;
        }
        there.push(r.0[11].to_le_bytes());
    }
    let Some(kind) = KINDS.iter().find(|k| there.contains(k)) else { return Ok(None) };
    // Large enough for a small window, and something every camera does thirty times a second.
    let mut r = Record::<52>::new(&[(0, CAPTURE), (2, 640), (3, 480), (4, u32::from_le_bytes(**kind)), (5, 1)]);
    r.ask(&f, S_FMT)?;
    // As often as it likes up to thirty times a second; not every camera can be told.
    let _ = Record::<51>::new(&[(0, CAPTURE), (3, 1), (4, 30)]).ask(&f, S_PARM);
    let kind = r.0[4].to_le_bytes();
    if !KINDS.contains(&&kind) {
        return Ok(None);
    }
    let mut c = Cam { f, kind, w: r.0[2] as usize, h: r.0[3] as usize, step: r.0[6] as usize, rooms: Vec::new() };
    let mut r = Record::<5>::new(&[(0, 4), (1, CAPTURE), (2, MMAP)]);
    r.ask(&c.f, REQBUFS)?;
    for i in 0..r.0[0] {
        let mut b = buffer(i);
        b.ask(&c.f, QUERYBUF)?;
        let (at, len) = (b.0[16] as libc::off_t, b.0[18] as usize);
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, c.f.as_raw_fd(), at) };
        if p == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error().into());
        }
        c.rooms.push((p, len));
        buffer(i).ask(&c.f, QBUF)?;
    }
    Record::<1>::new(&[(0, CAPTURE)]).ask(&c.f, STREAMON)?;
    Ok(Some(c))
}

pub fn lens() -> Result<Box<dyn Lens>> {
    let mut why = None;
    for n in 0..16 {
        match open(n) {
            Ok(Some(c)) => return Ok(Box::new(c)),
            Ok(None) => {}
            Err(e) => why = Some(e),
        }
    }
    Err(match why {
        Some(e) if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.raw_os_error() == Some(libc::EBUSY)) => {
            tr("摄像头正被别的软件用着", "Another program is using the camera").into()
        }
        Some(e) => e,
        None => tr("找不到能用的摄像头", "No camera that can be used").into(),
    })
}

/// Whole numbers out of television's colours, whose black is 16 and whose white is 235.
fn colour(y: u8, u: u8, v: u8) -> u32 {
    let (y, u, v) = ((y as i32 - 16) * 298, u as i32 - 128, v as i32 - 128);
    let c = |n: i32| ((n + 128) >> 8).clamp(0, 255) as u32;
    0xFF00_0000 | c(y + 409 * v) << 16 | c(y - 100 * u - 208 * v) << 8 | c(y + 516 * u)
}

fn pixels(kind: &[u8; 4], d: &[u8], (w, h, step): (usize, usize, usize)) -> Option<Image> {
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = d.get(y * step..)?;
        match kind {
            b"YUYV" => px.extend(row.get(..w * 2)?.as_chunks::<4>().0.iter().flat_map(|c| [colour(c[0], c[1], c[3]), colour(c[2], c[1], c[3])])),
            b"UYVY" => px.extend(row.get(..w * 2)?.as_chunks::<4>().0.iter().flat_map(|c| [colour(c[1], c[0], c[2]), colour(c[3], c[0], c[2])])),
            b"NV12" | b"NV21" => {
                let uv = d.get(h * step + y / 2 * step..)?.get(..w)?;
                let first = (kind == b"NV21") as usize;
                px.extend(row.get(..w)?.iter().enumerate().map(|(x, l)| colour(*l, uv[(x & !1) + first], uv[(x & !1) + 1 - first])));
            }
            b"YU12" | b"YV12" => {
                let (half, a) = (step / 2, h * step);
                let b = a + h / 2 * half;
                let (u, v) = if kind == b"YU12" { (a, b) } else { (b, a) };
                let part = |from: usize| d.get(from + y / 2 * half..)?.get(..w / 2);
                let (u, v) = (part(u)?, part(v)?);
                px.extend(row.get(..w)?.iter().enumerate().map(|(x, l)| colour(*l, u[(x / 2).min(w / 2 - 1)], v[(x / 2).min(w / 2 - 1)])));
            }
            b"BGR4" => px.extend(row.get(..w * 4)?.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes([c[0], c[1], c[2], 255]))),
            b"RGB3" => px.extend(row.get(..w * 3)?.as_chunks::<3>().0.iter().map(|c| u32::from_le_bytes([c[2], c[1], c[0], 255]))),
            _ => px.extend(row.get(..w * 3)?.as_chunks::<3>().0.iter().map(|c| u32::from_le_bytes([c[0], c[1], c[2], 255]))),
        }
    }
    (px.len() == w * h).then_some(Image { w: w as i32, h: h as i32, px })
}

impl Lens for Cam {
    fn look(&mut self) -> Result<Image> {
        loop {
            let mut p = libc::pollfd { fd: self.f.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            if unsafe { libc::poll(&mut p, 1, 5000) } == 0 {
                return Err(tr("摄像头没有送来画面", "The camera sends no picture").into());
            }
            let mut b = buffer(0);
            match b.ask(&self.f, DQBUF) {
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                r => r?,
            }
            let (i, used) = (b.0[0], b.0[2] as usize);
            let Some((room, len)) = self.rooms.get(i as usize) else { return Err("the camera is confused".into()) };
            let d = unsafe { std::slice::from_raw_parts(room.cast::<u8>(), used.min(*len)) };
            let pic = pixels(&self.kind, d, (self.w, self.h, self.step));
            buffer(i).ask(&self.f, QBUF)?;
            // Half a picture, as they come while a camera wakes up, is left out.
            if let Some(pic) = pic {
                return Ok(pic);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        assert_eq!((colour(16, 128, 128), colour(235, 128, 128), colour(81, 90, 240)), (0xFF00_0000, 0xFFFF_FFFF, 0xFFFF_0000));
        let yuyv = [81, 90, 81, 240, 16, 128, 235, 128, 0, 0];
        let i = pixels(b"YUYV", &yuyv, (4, 1, 10)).unwrap();
        assert_eq!(i.px, [0xFFFF_0000, 0xFFFF_0000, 0xFF00_0000, 0xFFFF_FFFF]);
        let nv12 = [81, 81, 81, 81, 90, 240];
        assert_eq!(pixels(b"NV12", &nv12, (2, 2, 2)).unwrap().px, [0xFFFF_0000; 4]);
        let yu12 = [81, 81, 81, 81, 90, 240];
        assert_eq!(pixels(b"YU12", &yu12, (2, 2, 2)).unwrap().px, [0xFFFF_0000; 4]);
        assert!(pixels(b"YUYV", &yuyv, (4, 2, 10)).is_none());
    }
}
