//! Cameras on Windows, by way of Media Foundation.

use super::film::{Any, Mf, made, part};
use crate::platform::{Lens, Result};
use jie_core::image::Image;
use jie_core::ui::tr;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows_core::{HRESULT, Interface};

const FIRST: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Somebody has forbidden it; another program has it.
const FORBIDDEN: HRESULT = HRESULT(0x8007_0005_u32 as i32);

struct Cam {
    from: IMFSourceReader,
    w: usize,
    h: usize,
    /// The first row in memory is the lowest one of the picture.
    upside_down: bool,
}

impl Cam {
    fn measure(&mut self) -> Result<()> {
        unsafe {
            let k = self.from.GetCurrentMediaType(FIRST)?;
            let size = k.GetUINT64(&MF_MT_FRAME_SIZE)?;
            (self.w, self.h) = ((size >> 32) as usize, size as u32 as usize);
            self.upside_down = k.GetUINT32(&MF_MT_DEFAULT_STRIDE).is_ok_and(|s| (s as i32) < 0);
        }
        Ok(())
    }
}

type Attributes = unsafe extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT;
type Sources = unsafe extern "system" fn(*mut std::ffi::c_void, *mut *mut Option<IMFActivate>, *mut u32) -> HRESULT;
type Reader = unsafe extern "system" fn(*mut std::ffi::c_void, *mut std::ffi::c_void, *mut Option<IMFSourceReader>) -> HRESULT;

fn cameras(all: Attributes) -> Result<Vec<IMFActivate>> {
    unsafe {
        let list = std::mem::transmute::<Any, Sources>(part("mf.dll", b"MFEnumDeviceSources\0")?);
        let a = made(|o| all(o, 1))?;
        a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        let (mut p, mut n) = (std::ptr::null_mut(), 0);
        list(a.as_raw(), &mut p, &mut n).ok()?;
        if p.is_null() {
            return Ok(Vec::new());
        }
        let out = (0..n as usize).filter_map(|i| (*p.add(i)).take()).collect();
        CoTaskMemFree(Some(p.cast()));
        Ok(out)
    }
}

fn open(mf: &Mf, all: Attributes, cam: &IMFActivate) -> Result<Cam> {
    unsafe {
        let reader = std::mem::transmute::<Any, Reader>(part("mfreadwrite.dll", b"MFCreateSourceReaderFromMediaSource\0")?);
        let from: IMFMediaSource = cam.ActivateObject()?;
        let a = made(|o| all(o, 1))?;
        // It may turn what the camera sends into plain pixels.
        a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let from = made(|o| reader(from.as_raw(), a.as_raw(), o))?;
        // Just large enough for a small window, and not slower than it has to be.
        let mut best: Option<(u64, IMFMediaType)> = None;
        for i in 0..400 {
            let Ok(k) = from.GetNativeMediaType(FIRST, i) else { break };
            let (size, rate) = (k.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0), k.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0));
            let (h, fps) = (size as u32 as u64, (rate >> 32) / (rate as u32 as u64).max(1));
            let bad = h.abs_diff(480) + if h < 480 { 10_000 } else { 0 } + if fps < 24 { 100_000 } else { 0 } + fps.saturating_sub(30);
            if best.as_ref().is_none_or(|b| bad < b.0) {
                best = Some((bad, k));
            }
        }
        if let Some((_, k)) = best {
            let _ = from.SetCurrentMediaType(FIRST, None, &k);
        }
        from.SetCurrentMediaType(FIRST, None, &mf.kind(MFMediaType_Video, MFVideoFormat_RGB32)?)?;
        let mut c = Cam { from, w: 0, h: 0, upside_down: false };
        c.measure()?;
        Ok(c)
    }
}

pub fn lens() -> Result<Box<dyn Lens>> {
    let mf = Mf::start()?;
    let all = unsafe { std::mem::transmute::<Any, Attributes>(part("mfplat.dll", b"MFCreateAttributes\0")?) };
    let mut why = None;
    for c in cameras(all)? {
        match open(&mf, all, &c).and_then(|mut c| c.look().map(|_| c)) {
            Ok(c) => return Ok(Box::new(c)),
            Err(e) => why = Some(e),
        }
    }
    let code = |e: &windows_core::Error| e.code();
    Err(match why.as_ref().map(|e| e.downcast_ref().map(code)) {
        None => tr("找不到能用的摄像头", "No camera that can be used").into(),
        Some(Some(FORBIDDEN)) => tr(
            "Windows 没让 Jie 用摄像头：在设置的“隐私和安全性”里打开",
            "Windows keeps the camera from Jie: allow it in Settings, Privacy & security",
        )
        .into(),
        Some(_) => tr("打不开摄像头，也许别的软件正在用", "The camera does not open; perhaps another program is using it").into(),
    })
}

impl Lens for Cam {
    fn look(&mut self) -> Result<Image> {
        // While a camera wakes up, it says something without a picture now and then.
        for _ in 0..300 {
            unsafe {
                let (mut flags, mut s) = (0, None);
                self.from.ReadSample(FIRST, 0, None, Some(&mut flags), None, Some(&mut s))?;
                if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 {
                    return Err(tr("摄像头停了", "The camera stopped").into());
                }
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    self.measure()?;
                }
                let Some(s) = s else { continue };
                let b = s.ConvertToContiguousBuffer()?;
                let (mut p, mut n) = (std::ptr::null_mut(), 0);
                b.Lock(&mut p, None, Some(&mut n))?;
                let d = std::slice::from_raw_parts(p, n as usize);
                let (w, h) = (self.w, self.h);
                let mut px = Vec::with_capacity(w * h);
                if w > 0 && d.len() >= w * h * 4 {
                    for y in 0..h {
                        let y = if self.upside_down { h - 1 - y } else { y };
                        px.extend(d[y * w * 4..][..w * 4].as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes([c[0], c[1], c[2], 255])));
                    }
                }
                b.Unlock()?;
                if !px.is_empty() {
                    return Ok(Image { w: w as i32, h: h as i32, px });
                }
            }
        }
        Err(tr("摄像头没有送来画面", "The camera sends no picture").into())
    }
}
