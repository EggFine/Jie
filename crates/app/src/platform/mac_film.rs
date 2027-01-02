//! Recording on macOS: ScreenCaptureKit shows the screen and plays what is heard, VideoToolbox
//! and AudioToolbox encode. The last two are only loaded when something is recorded.

use super::{Handed, Mac, displays, why};
use crate::platform::{Hands, Held, Result, Spec};
use block2::RcBlock;
use jie_core::geom::Rect;
use jie_core::input::{Key, Mods};
use jie_core::ui::tr;
use jie_film::cut::{Pack, Play, Rate, Show, Shown, Speaker};
use jie_film::mp4::{Codec, Track};
use jie_film::take::{Eye, Heard, Kept, Press, RATE, TICKS};
use jie_film::yuv::{Planes, pixels};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGEventFlags, CGEventSource, CGEventSourceStateID, CGMouseButton};
use objc2_core_media::{CMClock, CMSampleBuffer, CMTime};
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{SCContentFilter, SCStream, SCStreamConfiguration, SCStreamDelegate, SCStreamOutput, SCStreamOutputType, SCWindow};
use std::ffi::{CStr, c_void};
use std::ptr::{NonNull, null, null_mut};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

// ---- parts of the system that only recording needs ----------------------------------------

pub(super) unsafe fn part(lib: &CStr, name: &CStr) -> Result<*mut c_void> {
    let l = unsafe { libc::dlopen(lib.as_ptr(), libc::RTLD_NOW) };
    let p = if l.is_null() { null_mut() } else { unsafe { libc::dlsym(l, name.as_ptr()) } };
    if p.is_null() { Err(format!("macOS lacks {}", name.to_string_lossy()).into()) } else { Ok(p) }
}

const VIDEO: &CStr = c"/System/Library/Frameworks/VideoToolbox.framework/VideoToolbox";
const AUDIO: &CStr = c"/System/Library/Frameworks/AudioToolbox.framework/AudioToolbox";

macro_rules! get {
    ($lib:expr, $name:literal, $t:ty) => {
        std::mem::transmute::<*mut c_void, $t>(part($lib, $name)?)
    };
}

/// A name of the system that is a string behind a pointer.
unsafe fn word(lib: &CStr, name: &CStr) -> Result<&'static CFString> {
    unsafe { (*part(lib, name)?.cast::<*const CFString>()).as_ref() }.ok_or_else(|| "macOS lacks a name".into())
}

/// When something was, by the clock the system stamps its samples with.
fn when(t: CMTime) -> Instant {
    let now = unsafe { CMClock::host_time_clock().time().seconds() };
    let ago = (now - unsafe { t.seconds() }).clamp(0.0, 5.0);
    Instant::now().checked_sub(Duration::from_secs_f64(ago)).unwrap_or_else(Instant::now)
}

// ---- what the system shows ------------------------------------------------------------------

#[derive(Default)]
struct Seen {
    /// The newest picture, and whether nobody has looked at it yet.
    pic: Option<Handed<CFRetained<CFType>>>,
    fresh: bool,
    lost: Option<String>,
}

struct Ivars {
    seen: Arc<(Mutex<Seen>, Condvar)>,
    heard: Mutex<Option<Sender<Heard>>>,
}

define_class!(
    // SAFETY: NSObject has no rules for subclasses.
    #[unsafe(super(NSObject))]
    #[name = "JieWatcher"]
    #[ivars = Ivars]
    struct Watcher;

    unsafe impl NSObjectProtocol for Watcher {}

    unsafe impl SCStreamOutput for Watcher {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn output(&self, _: &SCStream, s: &CMSampleBuffer, kind: SCStreamOutputType) {
            if kind == SCStreamOutputType::Screen {
                // Without a picture it only says that nothing has changed.
                let Some(p) = (unsafe { s.image_buffer() }) else { return };
                let (m, c) = &*self.ivars().seen;
                let mut g = m.lock().unwrap();
                g.pic = Some(Handed(unsafe { CFRetained::cast_unchecked::<CFType>(p) }));
                g.fresh = true;
                c.notify_all();
            } else if let Some(tx) = &*self.ivars().heard.lock().unwrap()
                && let Some(sound) = plain(s)
            {
                let _ = tx.send(Heard { when: when(unsafe { s.presentation_time_stamp() }), sound });
            }
        }
    }

    unsafe impl SCStreamDelegate for Watcher {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _: &SCStream, e: &NSError) {
            self.ivars().seen.0.lock().unwrap().lost = Some(e.localizedDescription().to_string());
        }
    }
);

/// Sound comes as numbers with a point, all of the left before all of the right.
fn plain(s: &CMSampleBuffer) -> Option<Vec<i16>> {
    unsafe {
        let b = s.data_buffer()?;
        let n = b.data_length();
        let mut d = vec![0f32; n / 4];
        if b.copy_data_bytes(0, n, NonNull::new(d.as_mut_ptr())?.cast()) != 0 {
            return None;
        }
        let (l, r) = d.split_at(d.len() / 2);
        let v = |f: f32| (f * 32767.0) as i16;
        Some(l.iter().zip(r).flat_map(|(l, r)| [v(*l), v(*r)]).collect())
    }
}

struct Stream {
    s: Retained<SCStream>,
    c: Retained<SCStreamConfiguration>,
    _out: Retained<Watcher>,
}

fn stream(
    filter: &SCContentFilter,
    c: Retained<SCStreamConfiguration>,
    seen: Arc<(Mutex<Seen>, Condvar)>,
    heard: Option<Sender<Heard>>,
) -> Result<Stream> {
    unsafe {
        let sound = heard.is_some();
        let out = Watcher::alloc().set_ivars(Ivars { seen, heard: Mutex::new(heard) });
        let out: Retained<Watcher> = msg_send![super(out), init];
        let s = SCStream::initWithFilter_configuration_delegate(SCStream::alloc(), filter, &c, Some(ProtocolObject::from_ref(&*out)));
        let kind = if sound { SCStreamOutputType::Audio } else { SCStreamOutputType::Screen };
        s.addStreamOutput_type_sampleHandlerQueue_error(ProtocolObject::from_ref(&*out), kind, None)
            .map_err(|e| e.localizedDescription().to_string())?;
        let (tx, rx) = channel();
        s.startCaptureWithCompletionHandler(Some(&RcBlock::new(move |e: *mut NSError| {
            let _ = tx.send(if e.is_null() { None } else { Some(why(e)) });
        })));
        match rx.recv_timeout(Duration::from_secs(8)) {
            Ok(None) => Ok(Stream { s, c, _out: out }),
            Ok(Some(e)) => Err(e.into()),
            Err(_) => Err("the system did not answer".into()),
        }
    }
}

fn allowed() -> Result<()> {
    // Talks to the window server once, without which the rest gives up.
    let _ = objc2_core_graphics::CGMainDisplayID();
    if AnyClass::get(c"SCStream").is_none() {
        return Err(tr("录屏要 macOS 12.3 以上", "Recording needs macOS 12.3 or later").into());
    }
    if !objc2_core_graphics::CGPreflightScreenCaptureAccess() {
        return Err(tr("先在系统设置里允许 Jie 录屏", "Allow Jie to record the screen in System Settings first").into());
    }
    Ok(())
}

// ---- the encoder of the system -------------------------------------------------------------------

type Session = *mut c_void;
type Done = unsafe extern "C" fn(*mut c_void, *mut c_void, i32, u32, *mut CMSampleBuffer);
type Create = unsafe extern "C" fn(*const c_void, i32, i32, u32, *const c_void, *const c_void, *const c_void, Done, *mut c_void, *mut Session) -> i32;
type Encode = unsafe extern "C" fn(Session, *const CFType, CMTime, CMTime, *const CFDictionary, *mut c_void, *mut u32) -> i32;
type Finish = unsafe extern "C" fn(Session, CMTime) -> i32;
type Set = unsafe extern "C" fn(Session, *const CFString, *const CFType) -> i32;

type Ready = Mutex<Vec<Handed<CFRetained<CMSampleBuffer>>>>;

unsafe extern "C" fn encoded(to: *mut c_void, _: *mut c_void, status: i32, _: u32, s: *mut CMSampleBuffer) {
    if status == 0
        && let Some(s) = NonNull::new(s)
    {
        let to = unsafe { &*to.cast::<Ready>() };
        to.lock().unwrap().push(Handed(unsafe { CFRetained::retain(s) }));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Form {
    H264,
    Hevc,
    /// HEVC with see-through parts.
    Clear,
}

struct Coder {
    s: Session,
    ready: Box<Ready>,
    encode: Encode,
    finish: Finish,
    whole: CFRetained<CFDictionary<CFString, CFType>>,
}

impl Coder {
    fn new((w, h): (i32, i32), fps: u32, kind: Form, live: bool, rate: Rate) -> Result<Coder> {
        unsafe {
            let create = get!(VIDEO, c"VTCompressionSessionCreate", Create);
            let set = get!(VIDEO, c"VTSessionSetProperty", Set);
            let encode = get!(VIDEO, c"VTCompressionSessionEncodeFrame", Encode);
            let finish = get!(VIDEO, c"VTCompressionSessionCompleteFrames", Finish);
            let ready: Box<Ready> = Box::default();
            let mut s = null_mut();
            let hevc = kind != Form::H264;
            let kind = u32::from_be_bytes(match kind {
                Form::H264 => *b"avc1",
                Form::Hevc => *b"hvc1",
                Form::Clear => *b"muxa",
            });
            let to: *const Ready = &*ready;
            let r = create(null(), w, h, kind, null(), null(), null(), encoded, to.cast_mut().cast(), &mut s);
            if r != 0 || s.is_null() {
                return Err(format!("{} ({r})", tr("这台 Mac 没有这种视频的编码器", "This Mac has no encoder for such films")).into());
            }
            let yes: &CFType = CFBoolean::new(true).as_ref();
            let no: &CFType = CFBoolean::new(false).as_ref();
            let put = |name: &CStr, v: &CFType| word(VIDEO, name).map(|k| set(s, k, v)).unwrap_or(-1);
            put(c"kVTCompressionPropertyKey_RealTime", if live { yes } else { no });
            put(c"kVTCompressionPropertyKey_AllowFrameReordering", no);
            put(c"kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration", &CFNumber::new_i32(5));
            put(c"kVTCompressionPropertyKey_ExpectedFrameRate", &CFNumber::new_i32(fps as i32));
            let level = if hevc { c"kVTProfileLevel_HEVC_Main_AutoLevel" } else { c"kVTProfileLevel_H264_High_AutoLevel" };
            put(c"kVTCompressionPropertyKey_ProfileLevel", word(VIDEO, level)?);
            // The colours of HD television, whatever comes in.
            for (key, what) in [
                (c"kVTCompressionPropertyKey_ColorPrimaries", c"kCVImageBufferColorPrimaries_ITU_R_709_2"),
                (c"kVTCompressionPropertyKey_TransferFunction", c"kCVImageBufferTransferFunction_ITU_R_709_2"),
                (c"kVTCompressionPropertyKey_YCbCrMatrix", c"kCVImageBufferYCbCrMatrix_ITU_R_709_2"),
            ] {
                put(key, word(PIXELS, what)?);
            }
            let bits = |b: i64| put(c"kVTCompressionPropertyKey_AverageBitRate", &CFNumber::new_i64(b));
            if let Rate::Bits(b) = rate {
                bits(b as i64);
            } else if put(c"kVTCompressionPropertyKey_Quality", &CFNumber::new_f64(0.72)) != 0 {
                // Steps of a fixed size rather than bits of a fixed number, where it can.
                bits((w as i64 * h as i64 * fps.min(60) as i64 / 8).clamp(1_500_000, 50_000_000));
            }
            let key = word(VIDEO, c"kVTEncodeFrameOptionKey_ForceKeyFrame")?;
            let whole = CFDictionary::from_slices(&[key], &[yes]);
            Ok(Coder { s, ready, encode, finish, whole })
        }
    }

    fn put(&self, pic: &CFType, at: u64, key: bool) -> Result<()> {
        unsafe {
            let how = if key { (&raw const *self.whole).cast() } else { null() };
            match (self.encode)(self.s, pic, CMTime::new(at as i64, TICKS as i32), CMTime::new(0, 0), how, null_mut(), null_mut()) {
                0 => Ok(()),
                e => Err(format!("the encoder gave up ({e})").into()),
            }
        }
    }
}

/// An encoded picture, and the setup of the codec that hangs on it.
fn unwrap(s: &CMSampleBuffer, hevc: bool) -> Option<(Kept, Option<Vec<u8>>)> {
    unsafe {
        let b = s.data_buffer()?;
        let mut data = vec![0u8; b.data_length()];
        if b.copy_data_bytes(0, data.len(), NonNull::new(data.as_mut_ptr())?.cast()) != 0 {
            return None;
        }
        let t = s.presentation_time_stamp();
        let at = (t.value as i128 * TICKS as i128 / t.timescale.max(1) as i128) as u64;
        let setup = s.format_description().and_then(|f| {
            let atoms = f.extension(&CFString::from_static_str("SampleDescriptionExtensionAtoms"))?;
            let atoms: &CFDictionary = (*atoms).downcast_ref()?;
            let name = CFString::from_static_str(if hevc { "hvcC" } else { "avcC" });
            let d = atoms.value((&raw const *name).cast()).cast::<CFType>().as_ref()?;
            d.downcast_ref::<CFData>().map(|d| d.to_vec())
        });
        Some((Kept { at, key: jie_film::nal::is_key_packed(&data, hevc), data }, setup))
    }
}

/// Pictures on their way into a file.
struct Out {
    enc: Coder,
    kind: Form,
    size: (u32, u32),
    setup: Option<Vec<u8>>,
}

impl Out {
    fn new(size: (u32, u32), fps: u32, kind: Form, live: bool, rate: Rate) -> Result<Out> {
        Ok(Out { enc: Coder::new((size.0 as i32, size.1 as i32), fps, kind, live, rate)?, kind, size, setup: None })
    }

    fn put(&mut self, pic: &CFType, at: u64, key: bool, out: &mut Vec<Kept>) -> Result<()> {
        self.enc.put(pic, at, key)?;
        self.wrap(out);
        Ok(())
    }

    fn wrap(&mut self, out: &mut Vec<Kept>) {
        for s in std::mem::take(&mut *self.enc.ready.lock().unwrap()) {
            let Some((k, setup)) = unwrap(&s.0, self.kind != Form::H264) else { continue };
            if self.setup.is_none() {
                self.setup = setup;
            }
            out.push(k);
        }
    }
}

impl Pack for Out {
    fn pack(&mut self, px: &[u32], at: u64, out: &mut Vec<Kept>) -> Result<()> {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let pic = if self.kind == Form::Clear { see_through(px, w, h)? } else { picture(px, w, h)? };
        self.put(&pic, at, false, out)
    }

    fn rest(&mut self, out: &mut Vec<Kept>) -> Result<()> {
        unsafe { (self.enc.finish)(self.enc.s, CMTime::new(0, 0)) };
        self.wrap(out);
        Ok(())
    }

    fn track(&self) -> Option<Track> {
        let codec = if self.kind == Form::H264 { Codec::H264 } else { Codec::Hevc };
        Some(Track { codec, setup: self.setup.clone()?, rate: TICKS, size: self.size, name: "Picture" })
    }
}

pub fn clear((w, h): (usize, usize), fps: u32, rate: Rate) -> Result<Box<dyn Pack>> {
    Ok(Box::new(Out::new((w as u32, h as u32), fps, Form::Clear, false, rate)?))
}

pub fn pack((w, h): (usize, usize), fps: u32, hevc: bool, rate: Rate) -> Result<Box<dyn Pack>> {
    let kind = if hevc { Form::Hevc } else { Form::H264 };
    Ok(Box::new(Out::new((w as u32, h as u32), fps, kind, false, rate)?))
}

// ---- pictures as the system holds them -------------------------------------------------------

pub(super) const PIXELS: &CStr = c"/System/Library/Frameworks/CoreVideo.framework/CoreVideo";
const MEDIA: &CStr = c"/System/Library/Frameworks/CoreMedia.framework/CoreMedia";

pub(super) type Lock = unsafe extern "C" fn(*const CFType, u64) -> i32;
type Part<T> = unsafe extern "C" fn(*const CFType, usize) -> T;

/// Brightness and colour of a picture, each with the length of its rows, in memory for a
/// moment.
fn planes<T>(pic: &CFType, reading: bool, f: impl FnOnce([(*mut u8, usize); 2]) -> T) -> Result<T> {
    unsafe {
        let (lock, unlock) = (get!(PIXELS, c"CVPixelBufferLockBaseAddress", Lock), get!(PIXELS, c"CVPixelBufferUnlockBaseAddress", Lock));
        let base = get!(PIXELS, c"CVPixelBufferGetBaseAddressOfPlane", Part<*mut u8>);
        let wide = get!(PIXELS, c"CVPixelBufferGetBytesPerRowOfPlane", Part<usize>);
        if lock(pic, reading as u64) != 0 {
            return Err("a picture out of reach".into());
        }
        let out = f([0, 1].map(|i| (base(pic, i), wide(pic, i))));
        unlock(pic, reading as u64);
        Ok(out)
    }
}

const NV12: [u8; 4] = *b"420v";

/// Room for a picture in these dots, with the colours of HD television.
fn blank(w: usize, h: usize, dots: [u8; 4]) -> Result<CFRetained<CFType>> {
    type New = unsafe extern "C" fn(*const c_void, usize, usize, u32, *const c_void, *mut *mut CFType) -> i32;
    type Attach = unsafe extern "C" fn(*const CFType, *const CFString, *const CFString, u32);
    let mut p = null_mut();
    unsafe {
        let new = get!(PIXELS, c"CVPixelBufferCreate", New);
        let attach = get!(PIXELS, c"CVBufferSetAttachment", Attach);
        new(null(), w, h, u32::from_be_bytes(dots), null(), &mut p);
        let pic = CFRetained::from_raw(NonNull::new(p).ok_or("no room for a picture")?);
        for (key, what) in [
            (c"kCVImageBufferColorPrimariesKey", c"kCVImageBufferColorPrimaries_ITU_R_709_2"),
            (c"kCVImageBufferTransferFunctionKey", c"kCVImageBufferTransferFunction_ITU_R_709_2"),
            (c"kCVImageBufferYCbCrMatrixKey", c"kCVImageBufferYCbCrMatrix_ITU_R_709_2"),
        ] {
            attach(&*pic, word(PIXELS, key)?, word(PIXELS, what)?, 1);
        }
        Ok(pic)
    }
}

/// As it is, with what can be seen through.
fn see_through(px: &[u32], w: usize, h: usize) -> Result<CFRetained<CFType>> {
    type All<T> = unsafe extern "C" fn(*const CFType) -> T;
    let pic = blank(w, h, *b"BGRA")?;
    unsafe {
        let (lock, unlock) = (get!(PIXELS, c"CVPixelBufferLockBaseAddress", Lock), get!(PIXELS, c"CVPixelBufferUnlockBaseAddress", Lock));
        let base = get!(PIXELS, c"CVPixelBufferGetBaseAddress", All<*mut u8>);
        let wide = get!(PIXELS, c"CVPixelBufferGetBytesPerRow", All<usize>);
        if lock(&*pic, 0) != 0 {
            return Err("a picture out of reach".into());
        }
        let (to, wide) = (base(&*pic), wide(&*pic));
        for (y, row) in px.chunks_exact(w).enumerate() {
            std::ptr::copy_nonoverlapping(row.as_ptr().cast(), to.add(y * wide), w * 4);
        }
        unlock(&*pic, 0);
    }
    Ok(pic)
}

/// Turned into the colours of film here: the system would choose by the size which way.
fn picture(px: &[u32], w: usize, h: usize) -> Result<CFRetained<CFType>> {
    let mut from = Planes::new(w, h);
    from.fill(px, w, h);
    let pic = blank(w, h, NV12)?;
    unsafe {
        planes(&pic, false, |[(y, wide), (c, half)]| {
            for (r, row) in from.p[0].chunks_exact(w).enumerate() {
                std::ptr::copy_nonoverlapping(row.as_ptr(), y.add(r * wide), w);
            }
            for (r, (u, v)) in from.p[1].chunks_exact(w / 2).zip(from.p[2].chunks_exact(w / 2)).enumerate() {
                let to = std::slice::from_raw_parts_mut(c.add(r * half), w);
                to.as_chunks_mut::<2>().0.iter_mut().zip(u.iter().zip(v)).for_each(|(d, (u, v))| *d = [*u, *v]);
            }
        })?;
        Ok(pic)
    }
}

// ---- pictures out of a file --------------------------------------------------------------------

type Opened = Mutex<Vec<(CMTime, Handed<CFRetained<CFType>>)>>;
type GotPicture = unsafe extern "C" fn(*mut c_void, *mut c_void, i32, u32, *mut CFType, CMTime, CMTime);

unsafe extern "C" fn opened(to: *mut c_void, _: *mut c_void, status: i32, _: u32, p: *mut CFType, at: CMTime, _: CMTime) {
    if status == 0
        && let Some(p) = NonNull::new(p)
    {
        let to = unsafe { &*to.cast::<Opened>() };
        to.lock().unwrap().push((at, Handed(unsafe { CFRetained::retain(p) })));
    }
}

struct Back {
    s: Session,
    kind: CFRetained<CFType>,
    ready: Box<Opened>,
    size: (usize, usize),
}

pub fn show(t: &Track) -> Result<Box<dyn Show>> {
    type Describe = unsafe extern "C" fn(*const c_void, u32, i32, i32, *const c_void, *mut *mut CFType) -> i32;
    #[repr(C)]
    struct Answer(GotPicture, *mut c_void);
    type Open = unsafe extern "C" fn(*const c_void, *const CFType, *const c_void, *const c_void, *const Answer, *mut Session) -> i32;
    let hevc = t.codec == Codec::Hevc;
    let missing = || tr("这台 Mac 打不开这种视频", "This Mac cannot open such films");
    if !hevc && t.codec != Codec::H264 {
        return Err(missing().into());
    }
    unsafe {
        let describe = get!(MEDIA, c"CMVideoFormatDescriptionCreate", Describe);
        let open = get!(VIDEO, c"VTDecompressionSessionCreate", Open);
        let setup = CFData::from_bytes(&t.setup);
        let setup: &CFType = setup.as_ref();
        let atoms = CFDictionary::from_slices(&[&*CFString::from_static_str(if hevc { "hvcC" } else { "avcC" })], &[setup]);
        let atoms: &CFType = atoms.as_ref();
        let more = CFDictionary::from_slices(&[&*CFString::from_static_str("SampleDescriptionExtensionAtoms")], &[atoms]);
        let (mut kind, mut s) = (null_mut(), null_mut());
        let name = u32::from_be_bytes(if hevc { *b"hvc1" } else { *b"avc1" });
        describe(null(), name, t.size.0 as i32, t.size.1 as i32, (&raw const *more).cast(), &mut kind);
        let kind = CFRetained::from_raw(NonNull::new(kind).ok_or_else(missing)?);
        let kind_of = CFNumber::new_i32(i32::from_be_bytes(NV12));
        let kind_of: &CFType = kind_of.as_ref();
        let to = CFDictionary::from_slices(&[word(PIXELS, c"kCVPixelBufferPixelFormatTypeKey")?], &[kind_of]);
        let ready: Box<Opened> = Box::default();
        let me: *const Opened = &*ready;
        let r = open(null(), &*kind, null(), (&raw const *to).cast(), &Answer(opened, me.cast_mut().cast()), &mut s);
        if r != 0 || s.is_null() {
            return Err(format!("{} ({r})", missing()).into());
        }
        Ok(Box::new(Back { s, kind, ready, size: (t.size.0 as usize, t.size.1 as usize) }))
    }
}

impl Show for Back {
    fn show(&mut self, at: u64, data: &[u8], out: &mut Vec<Shown>) -> Result<()> {
        #[repr(C)]
        struct Times([CMTime; 3]);
        type Block =
            unsafe extern "C" fn(*const c_void, *mut c_void, usize, *const c_void, *const c_void, usize, usize, u32, *mut *mut CFType) -> i32;
        type Fill = unsafe extern "C" fn(*const c_void, *const CFType, usize, usize) -> i32;
        type Wrap = unsafe extern "C" fn(
            *const c_void,
            *const CFType,
            *const CFType,
            isize,
            isize,
            *const Times,
            isize,
            *const usize,
            *mut *mut CFType,
        ) -> i32;
        type Open = unsafe extern "C" fn(Session, *const CFType, u32, *mut c_void, *mut u32) -> i32;
        unsafe {
            let block = get!(MEDIA, c"CMBlockBufferCreateWithMemoryBlock", Block);
            let fill = get!(MEDIA, c"CMBlockBufferReplaceDataBytes", Fill);
            let wrap = get!(MEDIA, c"CMSampleBufferCreateReady", Wrap);
            let open = get!(VIDEO, c"VTDecompressionSessionDecodeFrame", Open);
            let n = data.len();
            let (mut b, mut s) = (null_mut(), null_mut());
            block(null(), null_mut(), n, null(), null(), 0, n, 1, &mut b);
            let b = CFRetained::from_raw(NonNull::new(b).ok_or("no room for a picture")?);
            fill(data.as_ptr().cast(), &*b, 0, n);
            let when = CMTime::new(at as i64, TICKS as i32);
            wrap(null(), &*b, &*self.kind, 1, 1, &Times([CMTime::new(0, 0), when, when]), 1, &n, &mut s);
            let s = CFRetained::from_raw(NonNull::new(s).ok_or("no room for a picture")?);
            let r = open(self.s, &*s, 0, null_mut(), null_mut());
            if r != 0 {
                return Err(format!("the decoder gave up ({r})").into());
            }
        }
        self.rest(out)
    }

    fn rest(&mut self, out: &mut Vec<Shown>) -> Result<()> {
        unsafe {
            let wait = get!(VIDEO, c"VTDecompressionSessionWaitForAsynchronousFrames", unsafe extern "C" fn(Session) -> i32);
            wait(self.s);
        }
        let (w, h) = self.size;
        for (at, p) in std::mem::take(&mut *self.ready.lock().unwrap()) {
            let mut px = Vec::new();
            planes(&p.0, true, |[(y, wide), (c, half)]| {
                let y = unsafe { std::slice::from_raw_parts(y, wide * h) };
                let c = unsafe { std::slice::from_raw_parts(c, half * h.div_ceil(2)) };
                pixels(y, wide, &|x, y| (c[y * half + x * 2], c[y * half + x * 2 + 1]), w, h, &mut px);
            })?;
            out.push(((at.value as i128 * TICKS as i128 / at.timescale.max(1) as i128) as u64, px));
        }
        Ok(())
    }
}

impl Drop for Back {
    fn drop(&mut self) {
        let end = || unsafe {
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(get!(VIDEO, c"VTDecompressionSessionInvalidate", unsafe extern "C" fn(Session)))
        };
        if let Ok(end) = end() {
            unsafe { end(self.s) };
        }
    }
}

struct Watch {
    seen: Arc<(Mutex<Seen>, Condvar)>,
    stream: Stream,
    now: Option<CFRetained<CFType>>,
    out: Out,
    /// Top left of the screen and how many pixels make a point.
    from: (f64, f64, f64),
}

pub fn eye(s: &Spec, r: Rect) -> Result<Box<dyn Eye>> {
    allowed()?;
    let d = displays().into_iter().find(|d| d.px.contains(r.center())).ok_or("no such screen")?;
    let all = Mac::content(true)?;
    unsafe {
        let screen = all.displays().iter().find(|s| s.displayID() == d.id).ok_or("no such screen")?;
        let left: Vec<Retained<SCWindow>> = all.windows().iter().filter(|w| s.without.contains(&w.windowID())).collect();
        let filter = SCContentFilter::initWithDisplay_excludingWindows(SCContentFilter::alloc(), &screen, &NSArray::from_retained_slice(&left));
        let c = SCStreamConfiguration::new();
        c.setWidth(r.w as usize);
        c.setHeight(r.h as usize);
        c.setMinimumFrameInterval(CMTime::new(1, s.fps as i32));
        c.setPixelFormat(u32::from_be_bytes(*b"420v"));
        c.setColorMatrix(objc2_core_graphics::kCGDisplayStreamYCbCrMatrix_ITU_R_709_2);
        c.setColorSpaceName(objc2_core_graphics::kCGColorSpaceSRGB);
        c.setShowsCursor(s.pointer);
        c.setQueueDepth(6);
        let from = (d.px.x as f64, d.px.y as f64, d.scale);
        c.setSourceRect(part(r.x, r.y, r, from));
        let seen: Arc<(Mutex<Seen>, Condvar)> = Arc::default();
        let out = Out::new((r.w as u32, r.h as u32), s.fps, if s.hevc { Form::Hevc } else { Form::H264 }, true, Rate::Good)?;
        let stream = stream(&filter, c, seen.clone(), None)?;
        return Ok(Box::new(Watch { seen, stream, now: None, out, from }));
    }
    /// The area in points, seen from the corner of its screen.
    fn part(x: i32, y: i32, r: Rect, (x0, y0, k): (f64, f64, f64)) -> CGRect {
        CGRect { origin: CGPoint { x: (x as f64 - x0) / k, y: (y as f64 - y0) / k }, size: CGSize { width: r.w as f64 / k, height: r.h as f64 / k } }
    }
}

impl Eye for Watch {
    fn look(&mut self, until: Instant) -> Result<bool> {
        std::thread::sleep(until.saturating_duration_since(Instant::now()));
        let (m, c) = &*self.seen;
        let mut g = m.lock().unwrap();
        if self.now.is_none() {
            // The first picture takes a moment.
            g = c.wait_timeout_while(g, Duration::from_secs(5), |g| g.pic.is_none() && g.lost.is_none()).unwrap().0;
        }
        if let Some(e) = g.lost.take() {
            return Err(e.into());
        }
        let fresh = std::mem::take(&mut g.fresh);
        let p = g.pic.as_ref().ok_or("the system shows nothing")?;
        self.now = Some(p.0.clone());
        Ok(fresh)
    }

    fn keep(&mut self, at: u64, key: bool, out: &mut Vec<Kept>) -> Result<()> {
        self.out.put(self.now.as_deref().ok_or("no picture")?, at, key, out)
    }

    fn rest(&mut self, out: &mut Vec<Kept>) -> Result<()> {
        unsafe { self.stream.s.stopCaptureWithCompletionHandler(None) };
        self.out.rest(out)
    }

    fn track(&self) -> Option<Track> {
        self.out.track()
    }

    fn follow(&mut self, x: i32, y: i32) {
        let k = self.from.2;
        unsafe {
            let r = self.stream.c.sourceRect();
            let origin = CGPoint { x: (x as f64 - self.from.0) / k, y: (y as f64 - self.from.1) / k };
            self.stream.c.setSourceRect(CGRect { origin, ..r });
            self.stream.s.updateConfiguration_completionHandler(&self.stream.c, None);
        }
    }
}

// ---- sound ------------------------------------------------------------------------------------------

#[repr(C)]
struct Kind {
    rate: f64,
    format: u32,
    flags: u32,
    packet_bytes: u32,
    packet_frames: u32,
    frame_bytes: u32,
    channels: u32,
    bits: u32,
    none: u32,
}

fn whole_numbers(channels: u32) -> Kind {
    // Signed, and without gaps.
    let b = channels * 2;
    Kind {
        rate: RATE as f64,
        format: u32::from_be_bytes(*b"lpcm"),
        flags: 12,
        packet_bytes: b,
        packet_frames: 1,
        frame_bytes: b,
        channels,
        bits: 16,
        none: 0,
    }
}

fn packed_sound() -> Kind {
    Kind { format: u32::from_be_bytes(*b"aac "), flags: 0, packet_bytes: 0, packet_frames: BLOCK as u32, frame_bytes: 0, bits: 0, ..whole_numbers(2) }
}

#[repr(C)]
struct Buffers {
    n: u32,
    /// What follows begins at a pointer's distance.
    gap: u32,
    channels: u32,
    bytes: u32,
    data: *mut c_void,
}

type Feed = unsafe extern "C" fn(*mut c_void, *mut u32, *mut Buffers, *mut *mut c_void, *mut c_void) -> i32;
type Convert = unsafe extern "C" fn(*mut c_void, Feed, *mut c_void, *mut u32, *mut Buffers, *mut c_void) -> i32;

/// The sound encoder that comes with macOS.
struct Aac {
    c: *mut c_void,
    convert: Convert,
}

const BLOCK: usize = 1024;
/// What `feed` says when there is no more for now.
const EMPTY: i32 = 1;

unsafe extern "C" fn feed(_: *mut c_void, n: *mut u32, to: *mut Buffers, _: *mut *mut c_void, from: *mut c_void) -> i32 {
    unsafe {
        let from = &mut *from.cast::<Option<&[i16]>>();
        let Some(b) = from.take() else {
            *n = 0;
            return EMPTY;
        };
        *n = b.len() as u32 / 2;
        *to = Buffers { n: 1, gap: 0, channels: 2, bytes: b.len() as u32 * 2, data: b.as_ptr().cast_mut().cast() };
        0
    }
}

pub fn press() -> Result<Box<dyn Press>> {
    unsafe {
        let new = get!(AUDIO, c"AudioConverterNew", unsafe extern "C" fn(*const Kind, *const Kind, *mut *mut c_void) -> i32);
        let set = get!(AUDIO, c"AudioConverterSetProperty", unsafe extern "C" fn(*mut c_void, u32, u32, *const c_void) -> i32);
        let convert = get!(AUDIO, c"AudioConverterFillComplexBuffer", Convert);
        let mut c = null_mut();
        if new(&whole_numbers(2), &packed_sound(), &mut c) != 0 {
            return Err("no encoder for sound".into());
        }
        let bits = 192_000u32;
        set(c, u32::from_be_bytes(*b"brat"), 4, (&raw const bits).cast());
        Ok(Box::new(Aac { c, convert }))
    }
}

/// The same here: every player knows it.
pub fn press_known() -> Result<Box<dyn Press>> {
    press()
}

/// Back from AAC, two channels at 48000.
struct Plain {
    c: *mut c_void,
    convert: Convert,
}

/// A packet, and its place for the converter: where it begins, and how long it is.
struct Packet<'a>(Option<&'a [u8]>, [u64; 2]);

unsafe extern "C" fn feed_packet(_: *mut c_void, n: *mut u32, to: *mut Buffers, about: *mut *mut c_void, from: *mut c_void) -> i32 {
    unsafe {
        let from = &mut *from.cast::<Packet>();
        let Some(d) = from.0.take() else {
            *n = 0;
            return EMPTY;
        };
        *n = 1;
        *to = Buffers { n: 1, gap: 0, channels: 2, bytes: d.len() as u32, data: d.as_ptr().cast_mut().cast() };
        // The second number holds how many moments differ from the usual, none, and the bytes.
        from.1 = [0, (d.len() as u64) << 32];
        if !about.is_null() {
            *about = from.1.as_mut_ptr().cast();
        }
        0
    }
}

pub use super::lens::lens;

pub fn play() -> Result<Box<dyn Play>> {
    unsafe {
        let new = get!(AUDIO, c"AudioConverterNew", unsafe extern "C" fn(*const Kind, *const Kind, *mut *mut c_void) -> i32);
        let convert = get!(AUDIO, c"AudioConverterFillComplexBuffer", Convert);
        let mut c = null_mut();
        if new(&packed_sound(), &whole_numbers(2), &mut c) != 0 {
            return Err("no decoder for sound".into());
        }
        Ok(Box::new(Plain { c, convert }))
    }
}

impl Play for Plain {
    fn play(&mut self, data: &[u8], out: &mut Vec<i16>) -> Result<()> {
        let mut from = Packet(Some(data), [0; 2]);
        loop {
            let mut d = vec![0i16; BLOCK * 2];
            let mut to = Buffers { n: 1, gap: 0, channels: 2, bytes: d.len() as u32 * 2, data: d.as_mut_ptr().cast() };
            let mut n = BLOCK as u32;
            let r = unsafe { (self.convert)(self.c, feed_packet, (&raw mut from).cast(), &mut n, &mut to, null_mut()) };
            out.extend(&d[..n as usize * 2]);
            match r {
                0 if n > 0 => {}
                0 | EMPTY => return Ok(()),
                e => return Err(format!("the decoder for sound gave up ({e})").into()),
            }
        }
    }
}

impl Press for Aac {
    fn block(&self) -> usize {
        BLOCK
    }

    fn put(&mut self, block: &[i16], out: &mut Vec<Vec<u8>>) -> Result<()> {
        let mut from = Some(block);
        loop {
            let mut d = vec![0u8; 2048];
            let mut to = Buffers { n: 1, gap: 0, channels: 2, bytes: d.len() as u32, data: d.as_mut_ptr().cast() };
            let mut n = 1;
            // Where the packet begins, how many moments it has, how long it is.
            let mut about = [0u64; 2];
            let r = unsafe { (self.convert)(self.c, feed, (&raw mut from).cast(), &mut n, &mut to, about.as_mut_ptr().cast()) };
            if n > 0 {
                d.truncate(to.bytes as usize);
                out.push(d);
            }
            match r {
                0 if n > 0 => {}
                0 | EMPTY => return Ok(()),
                e => return Err(format!("the encoder for sound gave up ({e})").into()),
            }
        }
    }

    fn track(&self) -> Option<Track> {
        // AAC of the usual kind, 48000, two channels.
        Some(Track { codec: Codec::Aac, setup: vec![0x11, 0x90], rate: RATE, size: (2, 0), name: "" })
    }

    fn early(&self) -> usize {
        2
    }
}

/// What the computer plays, or the microphone.
pub fn ear(mic: bool) -> Result<Receiver<Heard>> {
    let (tx, rx) = channel();
    if mic {
        microphone(tx)?;
        return Ok(rx);
    }
    allowed()?;
    unsafe {
        let screen = Mac::content(false)?.displays().firstObject().ok_or("no screen")?;
        let filter = SCContentFilter::initWithDisplay_excludingWindows(SCContentFilter::alloc(), &screen, &NSArray::new());
        let c = SCStreamConfiguration::new();
        if !msg_send![&c, respondsToSelector: objc2::sel!(setCapturesAudio:)] {
            return Err(tr("录电脑的声音要 macOS 13 以上", "Recording what the Mac plays needs macOS 13 or later").into());
        }
        c.setWidth(16);
        c.setHeight(16);
        c.setMinimumFrameInterval(CMTime::new(1, 1));
        c.setCapturesAudio(true);
        c.setSampleRate(RATE as isize);
        c.setChannelCount(2);
        // Runs until the process ends.
        std::mem::forget(stream(&filter, c, Arc::default(), Some(tx))?);
    }
    Ok(rx)
}

#[repr(C)]
struct Portion {
    room: u32,
    data: *mut c_void,
    bytes: u32,
}

#[repr(C)]
struct Stamp {
    sample: f64,
    host: u64,
}

type Got = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut Portion, *const Stamp, u32, *const c_void);
type Queue = unsafe extern "C" fn(*const Kind, Got, *mut c_void, *const c_void, *const c_void, u32, *mut *mut c_void) -> i32;
type Room = unsafe extern "C" fn(*mut c_void, u32, *mut *mut Portion) -> i32;
type Again = unsafe extern "C" fn(*mut c_void, *mut Portion, u32, *const c_void) -> i32;

struct Mic {
    to: Sender<Heard>,
    again: Again,
}

unsafe extern "C" fn spoken(me: *mut c_void, q: *mut c_void, b: *mut Portion, _: *const Stamp, _: u32, _: *const c_void) {
    unsafe {
        let (me, p) = (&*me.cast::<Mic>(), &*b);
        let s = std::slice::from_raw_parts(p.data.cast::<i16>(), p.bytes as usize / 2);
        // It has just ended.
        let ago = Duration::from_micros(s.len() as u64 * 1_000_000 / RATE as u64);
        let when = Instant::now().checked_sub(ago).unwrap_or_else(Instant::now);
        let _ = me.to.send(Heard { when, sound: s.iter().flat_map(|v| [*v, *v]).collect() });
        (me.again)(q, b, 0, null());
    }
}

struct Loud {
    q: *mut c_void,
    again: Again,
    /// Empty ones come back here.
    free: Receiver<Handed<*mut Portion>>,
    start: unsafe extern "C" fn(*mut c_void, *const c_void) -> i32,
    runs: bool,
}

const PIECE: usize = 1024;
const PIECES: usize = 5;

unsafe extern "C" fn played(to: *mut c_void, _: *mut c_void, b: *mut Portion) {
    let to = unsafe { &*to.cast::<Sender<Handed<*mut Portion>>>() };
    let _ = to.send(Handed(b));
}

pub fn speaker() -> Result<Box<dyn Speaker>> {
    type New = unsafe extern "C" fn(
        *const Kind,
        unsafe extern "C" fn(*mut c_void, *mut c_void, *mut Portion),
        *mut c_void,
        *const c_void,
        *const c_void,
        u32,
        *mut *mut c_void,
    ) -> i32;
    unsafe {
        let new = get!(AUDIO, c"AudioQueueNewOutput", New);
        let room = get!(AUDIO, c"AudioQueueAllocateBuffer", Room);
        let again = get!(AUDIO, c"AudioQueueEnqueueBuffer", Again);
        let start = get!(AUDIO, c"AudioQueueStart", unsafe extern "C" fn(*mut c_void, *const c_void) -> i32);
        let (tx, free) = channel();
        // Lives as long as the process, as the queue does.
        let me = Box::into_raw(Box::new(tx));
        let mut q = null_mut();
        if new(&whole_numbers(2), played, me.cast(), null(), null(), 0, &mut q) != 0 {
            return Err("no loudspeaker".into());
        }
        for _ in 0..PIECES {
            let mut b = null_mut();
            if room(q, PIECE as u32 * 4, &mut b) == 0 {
                let _ = (*me).send(Handed(b));
            }
        }
        Ok(Box::new(Loud { q, again, free, start, runs: false }))
    }
}

impl Speaker for Loud {
    fn say(&mut self, s: &[i16]) -> Result<()> {
        for part in s.chunks(PIECE * 2) {
            let b = self.free.recv_timeout(Duration::from_secs(2)).map_err(|_| "the loudspeaker does not answer")?.0;
            unsafe {
                std::ptr::copy_nonoverlapping(part.as_ptr(), (*b).data.cast(), part.len());
                (*b).bytes = part.len() as u32 * 2;
                (self.again)(self.q, b, 0, null());
                if !std::mem::replace(&mut self.runs, true) {
                    (self.start)(self.q, null());
                }
            }
        }
        Ok(())
    }

    fn late(&mut self) -> u64 {
        // All pieces that wait, and the way to the ear.
        if self.runs { (PIECE * PIECES * 1000 / RATE as usize) as u64 } else { 60 }
    }
}

impl Drop for Loud {
    fn drop(&mut self) {
        unsafe {
            if let Ok(stop) = part(AUDIO, c"AudioQueueStop") {
                let stop: unsafe extern "C" fn(*mut c_void, u8) -> i32 = std::mem::transmute(stop);
                stop(self.q, 1);
            }
        }
    }
}

fn microphone(to: Sender<Heard>) -> Result<()> {
    unsafe {
        let new = get!(AUDIO, c"AudioQueueNewInput", Queue);
        let room = get!(AUDIO, c"AudioQueueAllocateBuffer", Room);
        let again = get!(AUDIO, c"AudioQueueEnqueueBuffer", Again);
        let start = get!(AUDIO, c"AudioQueueStart", unsafe extern "C" fn(*mut c_void, *const c_void) -> i32);
        let me = Box::into_raw(Box::new(Mic { to, again }));
        let mut q = null_mut();
        let bad = || tr("用不了麦克风，看看系统设置里有没有允许", "The microphone cannot be used; see whether System Settings allows it");
        if new(&whole_numbers(1), spoken, me.cast(), null(), null(), 0, &mut q) != 0 {
            return Err(bad().into());
        }
        for _ in 0..4 {
            let mut b = null_mut();
            if room(q, RATE / 50 * 2, &mut b) == 0 {
                again(q, b, 0, null());
            }
        }
        if start(q, null()) != 0 { Err(bad().into()) } else { Ok(()) }
    }
}

// ---- mouse and keyboard, for those who watch the film -----------------------------------------

struct Looker {
    places: Vec<super::Display>,
    secret: Option<unsafe extern "C" fn() -> u8>,
}

pub fn hands() -> Result<Box<dyn Hands>> {
    let secret = unsafe { part(c"/System/Library/Frameworks/Carbon.framework/Carbon", c"IsSecureEventInputEnabled") };
    let secret = secret.ok().map(|p| unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> u8>(p) });
    Ok(Box::new(Looker { places: displays(), secret }))
}

impl Hands for Looker {
    fn look(&mut self) -> Held {
        let now = CGEventSourceStateID::CombinedSessionState;
        let button = |b| CGEventSource::button_state(now, b);
        let flags = CGEventSource::flags_state(now);
        let mut h = Held {
            at: Some(super::to_px(&self.places, super::mouse())),
            main: button(CGMouseButton::Left),
            other: button(CGMouseButton::Right) || button(CGMouseButton::Center),
            mods: Mods {
                ctrl: flags.contains(CGEventFlags::MaskCommand),
                shift: flags.contains(CGEventFlags::MaskShift),
                alt: flags.contains(CGEventFlags::MaskAlternate),
            },
            meta: flags.contains(CGEventFlags::MaskControl),
            keys: Vec::new(),
        };
        for code in (0..128u16).filter(|c| CGEventSource::key_state(now, *c)) {
            let named = super::CODES.iter().find(|k| k.0 == code).map(|k| k.1);
            h.keys.extend(named.or_else(|| super::LETTERS.iter().find(|l| l.1 == code).map(|l| Key::Char(l.0))));
        }
        h
    }

    fn secret(&mut self) -> Option<bool> {
        self.secret.map(|s| unsafe { s() != 0 })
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
