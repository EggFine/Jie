//! Recording on Windows: the screen from the graphics card, the encoders of Media Foundation,
//! sound from the mixer. None of it is loaded into the program that only waits.

use super::Surface;
use crate::platform::{Hands, Held, Result, Spec};
use jie_core::geom::{Point, Rect, pt, rect};
use jie_core::image::Image;
use jie_core::input::{Key, Mods};
use jie_core::light::Light;
use jie_film::cut::{Pack, Play, Rate, Show, Shown, Speaker};
use jie_film::mp4::{Codec, Track};
use jie_film::nal;
use jie_film::take::{Eye, Heard, Kept, Press, RATE, TICKS};
use jie_film::yuv::{Planes, pixels};
use std::mem::ManuallyDrop;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_MODE_ROTATION_IDENTITY};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{GUID, HRESULT, Interface, PCSTR};

// ---- libraries that only recording needs --------------------------------------------------

pub(super) type Any = unsafe extern "system" fn() -> isize;

pub(super) fn part(lib: &str, name: &[u8]) -> Result<Any> {
    unsafe {
        let m = LoadLibraryW(&windows_core::HSTRING::from(lib))?;
        GetProcAddress(m, PCSTR(name.as_ptr())).ok_or_else(|| format!("{lib} lacks a part").into())
    }
}

type Make<T> = unsafe extern "system" fn(*mut Option<T>) -> HRESULT;
type MakeBuffer = unsafe extern "system" fn(u32, *mut Option<IMFMediaBuffer>) -> HRESULT;
type List = unsafe extern "system" fn(
    GUID,
    u32,
    *const MFT_REGISTER_TYPE_INFO,
    *const MFT_REGISTER_TYPE_INFO,
    *mut *mut Option<IMFActivate>,
    *mut u32,
) -> HRESULT;

/// The few functions of Media Foundation that are not methods.
#[derive(Clone, Copy)]
pub(super) struct Mf {
    kind: Make<IMFMediaType>,
    sample: Make<IMFSample>,
    buffer: MakeBuffer,
    list: List,
}

pub(super) fn made<T>(f: impl FnOnce(*mut Option<T>) -> HRESULT) -> Result<T> {
    let mut out = None;
    f(&mut out).ok()?;
    Ok(out.ok_or("nothing was made")?)
}

impl Mf {
    pub(super) fn start() -> Result<Mf> {
        let p = |n: &[u8]| part("mfplat.dll", n);
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let begin: unsafe extern "system" fn(u32, u32) -> HRESULT = std::mem::transmute(p(b"MFStartup\0")?);
            begin(MF_VERSION, MFSTARTUP_LITE).ok()?;
            Ok(Mf {
                kind: std::mem::transmute::<Any, Make<IMFMediaType>>(p(b"MFCreateMediaType\0")?),
                sample: std::mem::transmute::<Any, Make<IMFSample>>(p(b"MFCreateSample\0")?),
                buffer: std::mem::transmute::<Any, MakeBuffer>(p(b"MFCreateMemoryBuffer\0")?),
                list: std::mem::transmute::<Any, List>(p(b"MFTEnumEx\0")?),
            })
        }
    }

    pub(super) fn kind(&self, major: GUID, sub: GUID) -> Result<IMFMediaType> {
        unsafe {
            let t = made(|o| (self.kind)(o))?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &major)?;
            t.SetGUID(&MF_MT_SUBTYPE, &sub)?;
            Ok(t)
        }
    }

    fn sample(&self, bytes: u32) -> Result<(IMFSample, IMFMediaBuffer)> {
        unsafe {
            let (s, b) = (made(|o| (self.sample)(o))?, made(|o| (self.buffer)(bytes, o))?);
            s.AddBuffer(&b)?;
            Ok((s, b))
        }
    }

    /// Everything that turns one kind into another, best first.
    fn list(&self, what: GUID, flags: MFT_ENUM_FLAG, major: GUID, from: GUID, to: GUID) -> Vec<IMFActivate> {
        let info = |sub| MFT_REGISTER_TYPE_INFO { guidMajorType: major, guidSubtype: sub };
        let (mut all, mut n) = (std::ptr::null_mut(), 0);
        unsafe {
            if (self.list)(what, flags.0 as u32, &info(from), &info(to), &mut all, &mut n).is_err() || all.is_null() {
                return Vec::new();
            }
            let out = (0..n as usize).filter_map(|i| (*all.add(i)).take()).collect();
            CoTaskMemFree(Some(all.cast()));
            out
        }
    }
}

// ---- an encoder or decoder ------------------------------------------------------------------

struct Made {
    data: Vec<u8>,
    time: i64,
    key: bool,
}

struct Coder {
    mf: Mf,
    t: IMFTransform,
    /// Those in graphics cards work on their own and say when they want more.
    events: Option<IMFMediaEventGenerator>,
    wants: u32,
    has: u32,
}

impl Coder {
    fn new(mf: Mf, a: &IMFActivate) -> Result<Coder> {
        unsafe {
            let t: IMFTransform = a.ActivateObject()?;
            let mut events = None;
            if let Ok(a) = t.GetAttributes()
                && a.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0
            {
                a.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                events = Some(t.cast()?);
            }
            Ok(Coder { mf, t, events, wants: 0, has: 0 })
        }
    }

    fn set(&self, what: &GUID, v: VARIANT) {
        if let Ok(api) = self.t.cast::<ICodecAPI>() {
            // Not every encoder knows every wish.
            let _ = unsafe { api.SetValue(what, &v) };
        }
    }

    /// What comes out is to be of this kind.
    fn choose(&self, sub: GUID) -> Result<()> {
        unsafe {
            for i in 0.. {
                let k = self.t.GetOutputAvailableType(0, i)?;
                // Of plain sound there is one with a point, too.
                if k.GetGUID(&MF_MT_SUBTYPE)? == sub && !k.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).is_ok_and(|b| b != 16) {
                    return Ok(self.t.SetOutputType(0, &k, 0)?);
                }
            }
        }
        Ok(())
    }

    fn begin(&self) -> Result<()> {
        unsafe {
            self.t.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            self.t.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        }
        Ok(())
    }

    #[allow(non_upper_case_globals)]
    fn listen(&mut self) -> bool {
        let mut over = false;
        while let Some(e) = self.events.as_ref().and_then(|e| unsafe { e.GetEvent(MF_EVENT_FLAG_NO_WAIT) }.ok()) {
            match MF_EVENT_TYPE(unsafe { e.GetType() }.unwrap_or(0) as i32) {
                METransformNeedInput => self.wants += 1,
                METransformHaveOutput => self.has += 1,
                METransformDrainComplete => over = true,
                _ => {}
            }
        }
        over
    }

    fn put(&mut self, bytes: usize, time: i64, long: i64, fill: &mut dyn FnMut(&mut [u8])) -> Result<()> {
        let end = Instant::now() + Duration::from_secs(2);
        while self.events.is_some() && self.wants == 0 {
            self.listen();
            if Instant::now() > end {
                return Err("the encoder does not answer".into());
            }
            std::thread::sleep(Duration::from_micros(300));
        }
        self.wants = self.wants.saturating_sub(1);
        unsafe {
            let (s, b) = self.mf.sample(bytes as u32)?;
            let mut p = std::ptr::null_mut();
            b.Lock(&mut p, None, None)?;
            fill(std::slice::from_raw_parts_mut(p, bytes));
            b.Unlock()?;
            b.SetCurrentLength(bytes as u32)?;
            s.SetSampleTime(time)?;
            s.SetSampleDuration(long)?;
            self.t.ProcessInput(0, &s, 0)?;
        }
        Ok(())
    }

    /// What is ready by now.
    fn take(&mut self, out: &mut Vec<Made>) -> Result<()> {
        loop {
            if self.events.is_some() {
                self.listen();
                if self.has == 0 {
                    return Ok(());
                }
                self.has -= 1;
            }
            unsafe {
                let info = self.t.GetOutputStreamInfo(0)?;
                let own = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
                let s = if own { None } else { Some(self.mf.sample(info.cbSize.max(1 << 16))?.0) };
                let mut b = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(s), ..Default::default() }];
                let mut status = 0;
                let r = self.t.ProcessOutput(0, &mut b, &mut status);
                let s = ManuallyDrop::take(&mut b[0].pSample);
                ManuallyDrop::drop(&mut b[0].pEvents);
                match r {
                    Ok(()) => {}
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        let t = self.t.GetOutputAvailableType(0, 0)?;
                        self.t.SetOutputType(0, &t, 0)?;
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                }
                let Some(s) = s else { continue };
                let b = s.ConvertToContiguousBuffer()?;
                let (mut p, mut n) = (std::ptr::null_mut(), 0);
                b.Lock(&mut p, None, Some(&mut n))?;
                let data = std::slice::from_raw_parts(p, n as usize).to_vec();
                b.Unlock()?;
                let key = s.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
                out.push(Made { data, time: s.GetSampleTime().unwrap_or(0), key });
            }
        }
    }

    fn end(&mut self, out: &mut Vec<Made>) -> Result<()> {
        unsafe {
            self.t.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
            self.t.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
        }
        let end = Instant::now() + Duration::from_secs(3);
        while self.events.is_some() && !self.listen() && Instant::now() < end {
            self.take(out)?;
            std::thread::sleep(Duration::from_millis(1));
        }
        self.take(out)
    }
}

// ---- the picture -------------------------------------------------------------------------------

/// Where a row of the picture begins.
type Rows<'a> = &'a dyn Fn(usize) -> *const u8;

/// The screen as the graphics card shows it.
struct Dup {
    context: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    stage: ID3D11Texture2D,
    /// Where the screen can be brighter than white.
    light: Option<Light>,
    /// The monitor.
    all: Rect,
}

impl Dup {
    /// `white`: what white is, where the screen can be brighter than that.
    fn new(r: Rect, white: Option<f32>) -> Result<Dup> {
        unsafe {
            type Factory = unsafe extern "system" fn(*const GUID, *mut Option<IDXGIFactory1>) -> HRESULT;
            let f: Factory = std::mem::transmute(part("dxgi.dll", b"CreateDXGIFactory1\0")?);
            let f = made(|o| f(&IDXGIFactory1::IID, o))?;
            for a in 0.. {
                let Ok(card) = f.EnumAdapters1(a) else { break };
                for o in 0.. {
                    let Ok(out) = card.EnumOutputs(o) else { break };
                    let d = out.GetDesc()?;
                    let c = d.DesktopCoordinates;
                    let all = rect(c.left, c.top, c.right - c.left, c.bottom - c.top);
                    if all.intersect(&r) == r && d.Rotation == DXGI_MODE_ROTATION_IDENTITY {
                        return Dup::on(&card, &out, all, r, white);
                    }
                }
            }
        }
        Err("no graphics card shows that area".into())
    }

    unsafe fn on(card: &IDXGIAdapter1, out: &IDXGIOutput, all: Rect, r: Rect, white: Option<f32>) -> Result<Dup> {
        type Device = unsafe extern "system" fn(
            *mut core::ffi::c_void,
            i32,
            HMODULE,
            u32,
            *const D3D_FEATURE_LEVEL,
            u32,
            u32,
            *mut Option<ID3D11Device>,
            *mut D3D_FEATURE_LEVEL,
            *mut Option<ID3D11DeviceContext>,
        ) -> HRESULT;
        unsafe {
            let f: Device = std::mem::transmute(part("d3d11.dll", b"D3D11CreateDevice\0")?);
            let (mut dev, mut ctx) = (None, None);
            let none = std::ptr::null_mut::<u8>();
            f(card.as_raw(), D3D_DRIVER_TYPE_UNKNOWN.0, HMODULE::default(), 0, none.cast(), 0, D3D11_SDK_VERSION, &mut dev, none.cast(), &mut ctx)
                .ok()?;
            let (dev, context) = (dev.ok_or("no device")?, ctx.ok_or("no device")?);
            let format = if white.is_some() { DXGI_FORMAT_R16G16B16A16_FLOAT } else { DXGI_FORMAT_B8G8R8A8_UNORM };
            let dup = if white.is_some() {
                out.cast::<IDXGIOutput5>()?.DuplicateOutput1(&dev, 0, &[format])?
            } else {
                out.cast::<IDXGIOutput1>()?.DuplicateOutput(&dev)?
            };
            let desc = D3D11_TEXTURE2D_DESC {
                Width: r.w as u32,
                Height: r.h as u32,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            let mut stage = None;
            dev.CreateTexture2D(&desc, None, Some(&mut stage))?;
            Ok(Dup { context, dup, stage: stage.ok_or("no texture")?, light: white.map(Light::new), all })
        }
    }

    /// Whether there is a new picture. An error when the screen was taken away, as by a
    /// game or the lock screen.
    fn shoot(&self, r: Rect, px: &mut [u32]) -> Result<bool> {
        self.look(r, 0, &mut |row| self.copy(row, r.w as usize, px))
    }

    fn copy(&self, row: Rows, wide: usize, px: &mut [u32]) {
        for (y, out) in px.chunks_exact_mut(wide).enumerate() {
            // SAFETY: eight bytes for each pixel of light and four otherwise, as asked for.
            match &self.light {
                Some(l) => l.row(unsafe { std::slice::from_raw_parts(row(y).cast(), wide) }, out, &mut |_, _| {}),
                None => out.copy_from_slice(unsafe { std::slice::from_raw_parts(row(y).cast(), wide) }),
            }
        }
    }

    /// What there is already. The card tells only what changes, and a still screen nothing:
    /// one pixel that changes makes it send all.
    fn first(&self, r: Rect, take: &mut dyn FnMut(Rows)) -> Result<()> {
        for turn in 0..20 {
            if self.look(r, 30, take)? {
                trace(&format!("there after {turn} looks"));
                return Ok(());
            }
            if turn == 0 {
                poke(r);
            }
        }
        Err("no picture".into())
    }

    /// `take` gets what tells where a row begins.
    fn look(&self, r: Rect, wait: u32, take: &mut dyn FnMut(Rows)) -> Result<bool> {
        unsafe {
            let (mut info, mut res) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
            match self.dup.AcquireNextFrame(wait, &mut info, &mut res) {
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
                e => e?,
            }
            let fresh = info.LastPresentTime != 0;
            let mut read = || -> Result<()> {
                let tex: ID3D11Texture2D = res.as_ref().ok_or("no picture")?.cast()?;
                let (x, y) = ((r.x - self.all.x) as u32, (r.y - self.all.y) as u32);
                let part = D3D11_BOX { left: x, top: y, front: 0, right: x + r.w as u32, bottom: y + r.h as u32, back: 1 };
                self.context.CopySubresourceRegion(&self.stage, 0, 0, 0, 0, &tex, 0, Some(&part));
                let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                self.context.Map(&self.stage, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
                take(&|y| m.pData.cast::<u8>().add(y * m.RowPitch as usize).cast_const());
                self.context.Unmap(&self.stage, 0);
                Ok(())
            };
            let done = if fresh { read() } else { Ok(()) };
            drop(res);
            self.dup.ReleaseFrame()?;
            done.map(|_| fresh)
        }
    }
}

/// A place on a screen that can be brighter than white, and how much brighter it was, again
/// for every `next`. `white` is what white is there, 1.0 standing for 80 nits.
pub fn light(r: Rect, white: f32, next: &mut dyn FnMut() -> bool, give: &mut dyn FnMut(&Image, Option<&Image>) -> Result<()>) -> Result<()> {
    // Whoever asks is waiting to show something, or has forgotten us.
    let last = std::sync::Arc::new(std::sync::Mutex::new(Instant::now()));
    let seen = last.clone();
    std::thread::spawn(move || {
        while seen.lock().is_ok_and(|t| t.elapsed() < Duration::from_secs(2)) {
            std::thread::sleep(Duration::from_millis(250));
        }
        std::process::exit(1);
    });
    let d = Dup::new(r, Some(white))?;
    let light = d.light.as_ref().ok_or("no light")?;
    let mut got = (Image::new(1, 1), None);
    // SAFETY: eight bytes for each pixel, as asked for.
    let mut take = |row: Rows| got = light.split(r.w, r.h, &|y| unsafe { std::slice::from_raw_parts(row(y).cast(), r.w as usize) });
    d.first(r, &mut take)?;
    loop {
        give(&got.0, got.1.as_ref())?;
        if !next() {
            return Ok(());
        }
        if let Ok(mut t) = last.lock() {
            *t = Instant::now();
        }
        let mut take = |row: Rows| got = light.split(r.w, r.h, &|y| unsafe { std::slice::from_raw_parts(row(y).cast(), r.w as usize) });
        while d.look(r, 0, &mut take)? {}
    }
}

/// A window of one pixel that cannot be seen, gone with this process.
fn poke(r: Rect) {
    unsafe {
        let style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST;
        if let Ok(w) = CreateWindowExW(style, windows_core::w!("Static"), None, WS_POPUP, r.x, r.y, 1, 1, None, None, None, None) {
            let _ = SetLayeredWindowAttributes(w, windows::Win32::Foundation::COLORREF(0), 1, LWA_ALPHA);
            let _ = ShowWindow(w, SW_SHOWNOACTIVATE);
        }
    }
}

struct Watch {
    r: Rect,
    dup: Option<Dup>,
    white: Option<f32>,
    /// When the card may be asked again.
    retry: Instant,
    begun: bool,
    clean: Vec<u32>,
    pic: Surface,
    pointer: bool,
    /// The pointer as it was drawn last: its shape and where it points.
    shown: (isize, Point),
    out: Out,
}

pub fn eye(s: &Spec, r: Rect) -> Result<Box<dyn Eye>> {
    let out = Out::new((r.w as usize, r.h as usize), s.fps, s.hevc, Rate::Good)?;
    let len = r.area() as usize;
    let white = super::lamp_at(r);
    let dup = Dup::new(r, white).inspect_err(|e| trace(&format!("not from the card: {e}"))).ok();
    Ok(Box::new(Watch {
        r,
        dup,
        white,
        retry: Instant::now(),
        begun: false,
        clean: vec![0; len],
        pic: Surface::new(r.w, r.h)?,
        pointer: s.pointer,
        shown: (0, pt(0, 0)),
        out,
    }))
}

fn trace(s: &str) {
    if std::env::var_os("JIE_TRACE").is_some() {
        eprintln!("film: {s}");
    }
}

/// Pictures on their way into a file.
struct Out {
    enc: Coder,
    hevc: bool,
    fps: u32,
    size: (usize, usize),
    setup: Option<Vec<u8>>,
}

pub fn pack(size: (usize, usize), fps: u32, hevc: bool, rate: Rate) -> Result<Box<dyn Pack>> {
    Ok(Box::new(Out::new(size, fps, hevc, rate)?))
}

impl Out {
    fn new(size: (usize, usize), fps: u32, hevc: bool, rate: Rate) -> Result<Out> {
        let mf = Mf::start()?;
        let to = if hevc { MFVideoFormat_HEVC } else { MFVideoFormat_H264 };
        let mut why = None;
        for flags in [MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT] {
            for a in mf.list(MFT_CATEGORY_VIDEO_ENCODER, flags | MFT_ENUM_FLAG_SORTANDFILTER, MFMediaType_Video, MFVideoFormat_NV12, to) {
                match prepare(mf, &a, size, fps, hevc, rate) {
                    Ok(enc) => {
                        trace(if enc.events.is_some() { "encoder in the card" } else { "encoder of the system" });
                        return Ok(Out { enc, hevc, fps, size, setup: None });
                    }
                    Err(e) => why = Some(e),
                }
            }
        }
        Err(why.unwrap_or_else(|| jie_core::ui::tr("这台电脑没有这种视频的编码器", "This computer has no encoder for such films").into()))
    }

    fn put(&mut self, px: &[u32], at: u64, key: bool, out: &mut Vec<Kept>) -> Result<()> {
        let (w, h) = self.size;
        let mut p = Planes::new(w, h);
        p.fill(px, w, h);
        if key {
            self.enc.set(&CODECAPI_AVEncVideoForceKeyFrame, VARIANT::from(1u32));
        }
        let long = 10_000_000 / self.fps as i64;
        self.enc.put(w * h * 3 / 2, ticks(at), long, &mut |d| {
            let (y, uv) = d.split_at_mut(w * h);
            y.copy_from_slice(&p.p[0]);
            for (d, (u, v)) in uv.as_chunks_mut::<2>().0.iter_mut().zip(p.p[1].iter().zip(&p.p[2])) {
                *d = [*u, *v];
            }
        })?;
        let mut made = Vec::new();
        self.enc.take(&mut made)?;
        self.wrap(made, out);
        Ok(())
    }

    fn wrap(&mut self, made: Vec<Made>, out: &mut Vec<Kept>) {
        for m in made {
            if self.setup.is_none() {
                self.setup = if self.hevc { nal::hevc_setup(&m.data) } else { nal::avc_setup(&m.data) };
            }
            out.push(Kept { at: clock(m.time), key: m.key || nal::is_key(&m.data, self.hevc), data: nal::packed(&m.data, self.hevc) });
        }
    }
}

impl Pack for Out {
    fn pack(&mut self, px: &[u32], at: u64, out: &mut Vec<Kept>) -> Result<()> {
        self.put(px, at, false, out)
    }

    fn rest(&mut self, out: &mut Vec<Kept>) -> Result<()> {
        let mut made = Vec::new();
        self.enc.end(&mut made)?;
        self.wrap(made, out);
        Ok(())
    }

    fn track(&self) -> Option<Track> {
        let codec = if self.hevc { Codec::Hevc } else { Codec::H264 };
        Some(Track { codec, setup: self.setup.clone()?, rate: TICKS, size: (self.size.0 as u32, self.size.1 as u32), name: "Picture" })
    }
}

fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

fn prepare(mf: Mf, a: &IMFActivate, (w, h): (usize, usize), fps: u32, hevc: bool, rate: Rate) -> Result<Coder> {
    let c = Coder::new(mf, a)?;
    unsafe {
        let common = |t: &IMFMediaType| -> Result<()> {
            t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w as u32, h as u32))?;
            t.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            // The colours of HD television.
            t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            Ok(())
        };
        let out = mf.kind(MFMediaType_Video, if hevc { MFVideoFormat_HEVC } else { MFVideoFormat_H264 })?;
        common(&out)?;
        // What a second may take, in bits: letters stay sharp, and little of it is used while
        // nothing moves.
        let good = (w as u64 * h as u64 * fps.min(60) as u64 / 8).clamp(1_500_000, 50_000_000) as u32;
        out.SetUINT32(&MF_MT_AVG_BITRATE, if let Rate::Bits(b) = rate { b } else { good })?;
        out.SetUINT32(&MF_MT_MPEG2_PROFILE, if hevc { 1 } else { eAVEncH264VProfile_High.0 as u32 })?;
        // Steps of a fixed size rather than bits of a fixed number, unless it must be small.
        if let Rate::Bits(b) = rate {
            c.set(&CODECAPI_AVEncCommonRateControlMode, VARIANT::from(eAVEncCommonRateControlMode_UnconstrainedVBR.0 as u32));
            c.set(&CODECAPI_AVEncCommonMeanBitRate, VARIANT::from(b));
        } else {
            c.set(&CODECAPI_AVEncCommonRateControlMode, VARIANT::from(eAVEncCommonRateControlMode_Quality.0 as u32));
            c.set(&CODECAPI_AVEncCommonQuality, VARIANT::from(78u32));
        }
        c.set(&CODECAPI_AVLowLatencyMode, VARIANT::from(true));
        c.set(&CODECAPI_AVEncMPVGOPSize, VARIANT::from(fps * 5));
        c.set(&CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(0u32));
        c.t.SetOutputType(0, &out, 0)?;
        let from = mf.kind(MFMediaType_Video, MFVideoFormat_NV12)?;
        common(&from)?;
        c.t.SetInputType(0, &from, 0)?;
    }
    c.begin()?;
    Ok(c)
}

impl Watch {
    /// A new picture of the screen, without the pointer.
    fn shoot(&mut self) -> Result<bool> {
        // The card tells only what changes from now on; what is there already comes the slow way.
        let first = !std::mem::replace(&mut self.begun, true);
        if self.dup.is_none() && Instant::now() > self.retry {
            self.dup = Dup::new(self.r, self.white).ok();
            self.retry = Instant::now() + Duration::from_secs(1);
        }
        // White would be far too white that way where the screen can be brighter than it.
        if let Some(d) = self.dup.as_ref().filter(|d| !first || d.light.is_some()) {
            let px = &mut self.clean;
            let got = if first { d.first(self.r, &mut |row| d.copy(row, self.r.w as usize, px)).map(|_| true) } else { d.shoot(self.r, px) };
            match got {
                Ok(fresh) => return Ok(fresh),
                Err(e) => {
                    trace(&format!("the card lost the screen: {e}"));
                    self.dup = None;
                }
            }
        }
        // The slow way, which always works.
        unsafe {
            let dc = GetDC(None);
            let _ = BitBlt(self.pic.dc, 0, 0, self.r.w, self.r.h, Some(dc), self.r.x, self.r.y, SRCCOPY);
            ReleaseDC(None, dc);
            let _ = GdiFlush();
        }
        let fresh = first || self.pic.px() != &self.clean[..];
        if fresh {
            self.clean.copy_from_slice(self.pic.px());
        }
        Ok(fresh)
    }

    fn cursor(&self) -> (isize, Point) {
        let mut c = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
        let seen = self.pointer && unsafe { GetCursorInfo(&mut c) }.is_ok() && c.flags.0 & CURSOR_SHOWING.0 != 0;
        if seen { (c.hCursor.0 as isize, pt(c.ptScreenPos.x, c.ptScreenPos.y)) } else { (0, pt(0, 0)) }
    }
}

impl Eye for Watch {
    fn look(&mut self, until: Instant) -> Result<bool> {
        std::thread::sleep(until.saturating_duration_since(Instant::now()));
        let fresh = self.shoot()?;
        let now = self.cursor();
        let near = self.r.grow(64);
        let moved = now != self.shown && (near.contains(now.1) || near.contains(self.shown.1));
        if !fresh && !moved {
            return Ok(false);
        }
        self.shown = now;
        self.pic.px().copy_from_slice(&self.clean);
        if now.0 != 0 && near.contains(now.1) {
            unsafe {
                let icon = HICON(now.0 as *mut _);
                let mut i = ICONINFO::default();
                if GetIconInfo(icon, &mut i).is_ok() {
                    let _ = DeleteObject(i.hbmMask.into());
                    let _ = DeleteObject(i.hbmColor.into());
                }
                let (x, y) = (now.1.x - i.xHotspot as i32 - self.r.x, now.1.y - i.yHotspot as i32 - self.r.y);
                let _ = DrawIconEx(self.pic.dc, x, y, icon, 0, 0, 0, None, DI_NORMAL);
                let _ = GdiFlush();
            }
        }
        Ok(true)
    }

    fn keep(&mut self, at: u64, key: bool, out: &mut Vec<Kept>) -> Result<()> {
        self.out.put(self.pic.px(), at, key, out)
    }

    fn rest(&mut self, out: &mut Vec<Kept>) -> Result<()> {
        self.out.rest(out)
    }

    fn track(&self) -> Option<Track> {
        self.out.track()
    }

    fn follow(&mut self, x: i32, y: i32) {
        let v = unsafe {
            rect(
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        let r = Rect { x: x.clamp(v.x, (v.right() - self.r.w).max(v.x)), y: y.clamp(v.y, (v.bottom() - self.r.h).max(v.y)), ..self.r };
        if r != self.r {
            self.r = r;
            // Another monitor needs another card; the same one only a fresh start.
            if self.dup.as_ref().is_some_and(|d| d.all.intersect(&r) != r) {
                self.dup = None;
                self.retry = Instant::now();
            }
        }
    }
}

/// From the film's clock to the one of Windows, in units of 100 ns, and back.
fn ticks(at: u64) -> i64 {
    (at * 1000 / 9) as i64
}

fn clock(time: i64) -> u64 {
    (time as u64 * 9).div_ceil(1000)
}

// ---- pictures out of a file --------------------------------------------------------------------

struct Back {
    c: Coder,
    hevc: bool,
    /// What the decoder has to know before the first picture.
    head: Vec<u8>,
    size: (usize, usize),
}

pub fn show(t: &Track) -> Result<Box<dyn Show>> {
    let hevc = t.codec == Codec::Hevc;
    let missing = || jie_core::ui::tr("这台电脑打不开这种视频", "This computer cannot open such films");
    if !hevc && t.codec != Codec::H264 {
        return Err(missing().into());
    }
    let mf = Mf::start()?;
    let from = if hevc { MFVideoFormat_HEVC } else { MFVideoFormat_H264 };
    let flags = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER;
    let all = mf.list(MFT_CATEGORY_VIDEO_DECODER, flags, MFMediaType_Video, from, MFVideoFormat_NV12);
    let c = Coder::new(mf, all.first().ok_or_else(missing)?)?;
    unsafe {
        // Pictures come in the order they are shown, so none has to wait for another.
        if let Ok(a) = c.t.GetAttributes() {
            let _ = a.SetUINT32(&CODECAPI_AVLowLatencyMode, 1);
        }
        let k = mf.kind(MFMediaType_Video, from)?;
        k.SetUINT64(&MF_MT_FRAME_SIZE, pair(t.size.0, t.size.1))?;
        k.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        c.t.SetInputType(0, &k, 0)?;
        c.choose(MFVideoFormat_NV12)?;
    }
    c.begin()?;
    let head = nal::head(&t.setup, hevc).ok_or_else(missing)?;
    Ok(Box::new(Back { c, hevc, head, size: (t.size.0 as usize, t.size.1 as usize) }))
}

impl Back {
    fn unwrap(&mut self, made: Vec<Made>, out: &mut Vec<Shown>) -> Result<()> {
        if made.is_empty() {
            return Ok(());
        }
        // Rows may be longer and more than what is seen of them.
        let (wide, high) = unsafe {
            let k = self.c.t.GetOutputCurrentType(0)?;
            let size = k.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let row = k.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(0) as usize;
            (row.max((size >> 32) as usize), size as u32 as usize)
        };
        let (w, h) = self.size;
        for m in made {
            if m.data.len() < wide * high * 3 / 2 || w > wide || h > high {
                return Err("an odd picture came out".into());
            }
            let (y, c) = m.data.split_at(wide * high);
            let mut px = Vec::new();
            pixels(y, wide, &|x, y| (c[y * wide + x * 2], c[y * wide + x * 2 + 1]), w, h, &mut px);
            out.push((clock(m.time), px));
        }
        Ok(())
    }
}

impl Show for Back {
    fn show(&mut self, at: u64, data: &[u8], out: &mut Vec<Shown>) -> Result<()> {
        let mut d = if nal::is_key_packed(data, self.hevc) { self.head.clone() } else { Vec::new() };
        nal::unpacked(data, &mut d);
        self.c.put(d.len(), ticks(at), 0, &mut |to| to.copy_from_slice(&d))?;
        let mut made = Vec::new();
        self.c.take(&mut made)?;
        self.unwrap(made, out)
    }

    fn rest(&mut self, out: &mut Vec<Shown>) -> Result<()> {
        let mut made = Vec::new();
        self.c.end(&mut made)?;
        self.unwrap(made, out)
    }
}

// ---- sound ------------------------------------------------------------------------------------

/// The sound encoder that comes with Windows.
struct Aac {
    c: Coder,
    setup: Vec<u8>,
    n: i64,
}

const BLOCK: usize = 1024;

pub fn press() -> Result<Box<dyn Press>> {
    let mf = Mf::start()?;
    let all = mf.list(
        MFT_CATEGORY_AUDIO_ENCODER,
        MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
        MFMediaType_Audio,
        MFAudioFormat_PCM,
        MFAudioFormat_AAC,
    );
    let c = Coder::new(mf, all.first().ok_or("no encoder for sound")?)?;
    let common = |t: &IMFMediaType, bytes: u32| -> Result<()> {
        unsafe {
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes)?;
        }
        Ok(())
    };
    let setup = unsafe {
        let from = mf.kind(MFMediaType_Audio, MFAudioFormat_PCM)?;
        common(&from, RATE * 4)?;
        from.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        c.t.SetInputType(0, &from, 0)?;
        let to = mf.kind(MFMediaType_Audio, MFAudioFormat_AAC)?;
        common(&to, 24_000)?;
        to.SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29)?;
        c.t.SetOutputType(0, &to, 0)?;
        // Twelve bytes about the format come before what players want to know.
        let t = c.t.GetOutputCurrentType(0)?;
        let mut d = vec![0; t.GetBlobSize(&MF_MT_USER_DATA)? as usize];
        t.GetBlob(&MF_MT_USER_DATA, &mut d, None)?;
        d.get(12..14).ok_or("an odd encoder for sound")?.to_vec()
    };
    c.begin()?;
    Ok(Box::new(Aac { c, setup, n: 0 }))
}

struct Plain(Coder, i64);

/// Back from AAC, two channels at 48000.
pub use super::lens::lens;

pub fn play() -> Result<Box<dyn Play>> {
    let mf = Mf::start()?;
    let flags = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER;
    let all = mf.list(MFT_CATEGORY_AUDIO_DECODER, flags, MFMediaType_Audio, MFAudioFormat_AAC, MFAudioFormat_PCM);
    let c = Coder::new(mf, all.first().ok_or("no decoder for sound")?)?;
    unsafe {
        let k = mf.kind(MFMediaType_Audio, MFAudioFormat_AAC)?;
        k.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        k.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        k.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
        k.SetBlob(&MF_MT_USER_DATA, &[0, 0, 0x29, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x11, 0x90])?;
        c.t.SetInputType(0, &k, 0)?;
    }
    c.choose(MFAudioFormat_PCM)?;
    c.begin()?;
    Ok(Box::new(Plain(c, 0)))
}

impl Plain {
    fn add(made: Vec<Made>, out: &mut Vec<i16>) {
        made.iter().for_each(|m| out.extend(m.data.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b))));
    }
}

impl Play for Plain {
    fn play(&mut self, data: &[u8], out: &mut Vec<i16>) -> Result<()> {
        let long = BLOCK as i64 * 10_000_000 / RATE as i64;
        self.0.put(data.len(), self.1 * long, long, &mut |d| d.copy_from_slice(data))?;
        self.1 += 1;
        let mut made = Vec::new();
        self.0.take(&mut made)?;
        Plain::add(made, out);
        Ok(())
    }

    fn rest(&mut self, out: &mut Vec<i16>) -> Result<()> {
        let mut made = Vec::new();
        self.0.end(&mut made)?;
        Plain::add(made, out);
        Ok(())
    }
}

/// The same here: every player knows it.
pub fn press_known() -> Result<Box<dyn Press>> {
    press()
}

impl Press for Aac {
    fn block(&self) -> usize {
        BLOCK
    }

    fn put(&mut self, block: &[i16], out: &mut Vec<Vec<u8>>) -> Result<()> {
        let long = BLOCK as i64 * 10_000_000 / RATE as i64;
        self.c.put(block.len() * 2, self.n * long, long, &mut |d| {
            d.as_chunks_mut::<2>().0.iter_mut().zip(block).for_each(|(d, s)| *d = s.to_le_bytes());
        })?;
        self.n += 1;
        let mut made = Vec::new();
        self.c.take(&mut made)?;
        out.extend(made.into_iter().map(|m| m.data));
        Ok(())
    }

    fn rest(&mut self, out: &mut Vec<Vec<u8>>) -> Result<()> {
        let mut made = Vec::new();
        self.c.end(&mut made)?;
        out.extend(made.into_iter().map(|m| m.data));
        Ok(())
    }

    fn track(&self) -> Option<Track> {
        Some(Track { codec: Codec::Aac, setup: self.setup.clone(), rate: RATE, size: (2, 0), name: "" })
    }

    fn early(&self) -> usize {
        0
    }
}

fn plain_sound() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 2,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 4,
        nBlockAlign: 4,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}

struct Loud(IAudioClient, IAudioRenderClient, u32);

pub fn speaker() -> Result<Box<dyn Speaker>> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let c: IAudioClient = all.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        // A tenth of a second waits at most.
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &plain_sound(), None)?;
        let (s, room) = (c.GetService()?, c.GetBufferSize()?);
        c.Start()?;
        Ok(Box::new(Loud(c, s, room)))
    }
}

impl Speaker for Loud {
    fn say(&mut self, mut s: &[i16]) -> Result<()> {
        let end = Instant::now() + Duration::from_secs(2);
        while !s.is_empty() {
            unsafe {
                let n = (self.2 - self.0.GetCurrentPadding()?).min(s.len() as u32 / 2);
                if n == 0 {
                    if Instant::now() > end {
                        return Err("the loudspeaker does not answer".into());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                let to = self.1.GetBuffer(n)?;
                std::ptr::copy_nonoverlapping(s.as_ptr(), to.cast(), n as usize * 2);
                self.1.ReleaseBuffer(n, 0)?;
                s = &s[n as usize * 2..];
            }
        }
        Ok(())
    }

    fn late(&mut self) -> u64 {
        let wait = unsafe { self.0.GetCurrentPadding() }.unwrap_or(0);
        let way = unsafe { self.0.GetStreamLatency() }.unwrap_or(0).max(0) as u64 / 10_000;
        wait as u64 * 1000 / RATE as u64 + way
    }
}

/// What the computer plays, or the microphone.
pub fn ear(mic: bool) -> Result<Receiver<Heard>> {
    let (tx, rx) = channel();
    let (ready, answer) = channel::<std::result::Result<(), String>>();
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let open = || -> windows_core::Result<(IAudioClient, IAudioCaptureClient)> {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let d = all.GetDefaultAudioEndpoint(if mic { eCapture } else { eRender }, eConsole)?;
            let c: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
            let kind = plain_sound();
            let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            if !mic {
                flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
            }
            c.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &kind, None)?;
            let s = c.GetService()?;
            c.Start()?;
            Ok((c, s))
        };
        let (_client, s) = match open() {
            Ok(c) => c,
            Err(e) => {
                let _ = ready.send(Err(e.to_string()));
                return;
            }
        };
        let _ = ready.send(Ok(()));
        let mut ticks = 1;
        let _ = QueryPerformanceFrequency(&mut ticks);
        loop {
            std::thread::sleep(Duration::from_millis(10));
            loop {
                match s.GetNextPacketSize() {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(_) => return,
                }
                let (mut p, mut n, mut flags, mut at) = (std::ptr::null_mut(), 0, 0, 0);
                if s.GetBuffer(&mut p, &mut n, &mut flags, None, Some(&mut at)).is_err() {
                    return;
                }
                let mut sound = vec![0i16; n as usize * 2];
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 {
                    std::ptr::copy_nonoverlapping(p.cast::<i16>(), sound.as_mut_ptr(), sound.len());
                }
                let _ = s.ReleaseBuffer(n);
                // It says when the first of it was heard, by the clock of the processor.
                let mut now = 0;
                let _ = QueryPerformanceCounter(&mut now);
                let now = (now as i128 * 10_000_000 / ticks as i128) as u64;
                let ago = Duration::from_nanos(now.saturating_sub(at).min(20_000_000) * 100);
                let when = Instant::now().checked_sub(ago).unwrap_or_else(Instant::now);
                if tx.send(Heard { when, sound }).is_err() {
                    return;
                }
            }
        }
    });
    match answer.recv() {
        Ok(Ok(())) => Ok(rx),
        _ if mic => {
            Err(jie_core::ui::tr("用不了麦克风，看看系统设置里有没有允许", "The microphone cannot be used; see whether Windows allows it").into())
        }
        _ => Err(jie_core::ui::tr("听不到电脑的声音", "The sound of the computer cannot be heard").into()),
    }
}

// ---- mouse and keyboard, for those who watch the film -----------------------------------------

struct Looker {
    asks: Option<IUIAutomation>,
}

pub fn hands() -> Result<Box<dyn Hands>> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        Ok(Box::new(Looker { asks: CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL).ok() }))
    }
}

impl Hands for Looker {
    fn look(&mut self) -> Held {
        let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) } < 0;
        // The buttons as they are used: left-handers swap them.
        let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
        let (main, other) = if swapped { (VK_RBUTTON, VK_LBUTTON) } else { (VK_LBUTTON, VK_RBUTTON) };
        let mut h = Held {
            at: Some(super::cursor_pos()),
            main: down(main),
            other: down(other) || down(VK_MBUTTON),
            mods: Mods { ctrl: down(VK_CONTROL), shift: down(VK_SHIFT), alt: down(VK_MENU) },
            meta: down(VK_LWIN) || down(VK_RWIN),
            keys: Vec::new(),
        };
        for vk in (8..=0xFEu16).filter(|k| !matches!(k, 0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0x90 | 0x91 | 0xA0..=0xA5)) {
            if down(VIRTUAL_KEY(vk)) {
                h.keys.push(super::key_of(vk as u32));
            }
        }
        h.keys.retain(|k| *k != Key::Other);
        h
    }

    fn secret(&mut self) -> Option<bool> {
        let a = self.asks.as_ref()?;
        unsafe { a.GetFocusedElement().and_then(|e| e.CurrentIsPassword()).ok().map(|b| b.as_bool()) }
    }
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
        pictures(true);
    }

    #[test]
    fn sound_there_and_back() {
        sound();
    }
}
