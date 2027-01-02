//! Cameras on macOS, by way of AVFoundation, which is loaded only when a camera is wanted.

use super::film::{Lock, PIXELS, part};
use crate::platform::{Lens, Result};
use block2::RcBlock;
use jie_core::image::Image;
use jie_core::ui::tr;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject, NSObjectProtocol};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::CFType;
use objc2_core_media::CMSampleBuffer;
use objc2_foundation::{NSDictionary, NSError, NSNumber, NSString};
use std::ffi::{CStr, c_char, c_void};
use std::ptr::{null, null_mut};
use std::sync::mpsc::channel;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const AV: &CStr = c"/System/Library/Frameworks/AVFoundation.framework/AVFoundation";

unsafe extern "C" {
    fn dispatch_queue_create(name: *const c_char, kind: *const c_void) -> *mut AnyObject;
}

type Newest = Arc<(Mutex<Option<Image>>, Condvar)>;

define_class!(
    // SAFETY: NSObject has no rules for subclasses.
    #[unsafe(super(NSObject))]
    #[name = "JieLens"]
    #[ivars = Newest]
    struct Looker;

    unsafe impl NSObjectProtocol for Looker {}

    impl Looker {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn output(&self, _: &AnyObject, s: &CMSampleBuffer, _: &AnyObject) {
            let Some(p) = (unsafe { s.image_buffer() }) else { return };
            if let Ok(img) = pixels(&p) {
                let (m, c) = &**self.ivars();
                *m.lock().unwrap() = Some(img);
                c.notify_all();
            }
        }
    }
);

fn pixels(p: &CFType) -> Result<Image> {
    type Ask<T> = unsafe extern "C" fn(*const CFType) -> T;
    unsafe {
        let f = |n: &CStr| part(PIXELS, n);
        let lock = std::mem::transmute::<*mut c_void, Lock>(f(c"CVPixelBufferLockBaseAddress")?);
        let unlock = std::mem::transmute::<*mut c_void, Lock>(f(c"CVPixelBufferUnlockBaseAddress")?);
        let size = |n: &CStr| Ok::<_, Box<dyn std::error::Error + Send + Sync>>(std::mem::transmute::<*mut c_void, Ask<usize>>(f(n)?)(p));
        let (w, h, step) = (size(c"CVPixelBufferGetWidth")?, size(c"CVPixelBufferGetHeight")?, size(c"CVPixelBufferGetBytesPerRow")?);
        let base = std::mem::transmute::<*mut c_void, Ask<*const u8>>(f(c"CVPixelBufferGetBaseAddress")?);
        if lock(p, 1) != 0 {
            return Err("a picture out of reach".into());
        }
        let from = base(p);
        let mut px = Vec::with_capacity(w * h);
        if !from.is_null() && step >= w * 4 {
            for y in 0..h {
                let row = std::slice::from_raw_parts(from.add(y * step), w * 4);
                px.extend(row.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes([c[0], c[1], c[2], 255])));
            }
        }
        unlock(p, 1);
        if px.is_empty() { Err("no picture".into()) } else { Ok(Image { w: w as i32, h: h as i32, px }) }
    }
}

struct Cam {
    newest: Newest,
    _all: [Retained<AnyObject>; 3],
    _looker: Retained<Looker>,
}

unsafe fn word(name: &CStr) -> Result<&'static NSString> {
    unsafe { (*part(AV, name)?.cast::<*const NSString>()).as_ref() }.ok_or_else(|| "macOS lacks a name".into())
}

pub fn lens() -> Result<Box<dyn Lens>> {
    let class = |n: &CStr| AnyClass::get(n).ok_or("macOS has no cameras");
    unsafe {
        let video = word(c"AVMediaTypeVideo")?;
        let devices = class(c"AVCaptureDevice")?;
        let device: Option<Retained<AnyObject>> = msg_send![devices, defaultDeviceWithMediaType: video];
        let device = device.ok_or(tr("找不到能用的摄像头", "No camera that can be used"))?;
        let mut may: isize = msg_send![devices, authorizationStatusForMediaType: video];
        if may == 0 {
            let (tx, rx) = channel();
            let done = RcBlock::new(move |ok: Bool| _ = tx.send(ok.as_bool()));
            let _: () = msg_send![devices, requestAccessForMediaType: video, completionHandler: &*done];
            may = if rx.recv_timeout(Duration::from_secs(120)).unwrap_or(false) { 3 } else { 2 };
        }
        if may != 3 {
            return Err(
                tr("先在系统设置的“隐私与安全性 › 摄像头”里允许 Jie", "Allow Jie in System Settings, Privacy & Security, Camera first").into()
            );
        }
        let mut e: *mut NSError = null_mut();
        let input: Option<Retained<AnyObject>> = msg_send![class(c"AVCaptureDeviceInput")?, deviceInputWithDevice: &*device, error: &mut e];
        let busy = tr("打不开摄像头，也许别的软件正在用", "The camera does not open; perhaps another program is using it");
        let input = input.ok_or(busy)?;
        let session: Retained<AnyObject> = msg_send![class(c"AVCaptureSession")?, new];
        // Just large enough for a small window.
        let size = word(c"AVCaptureSessionPreset640x480")?;
        let can: bool = msg_send![&*session, canSetSessionPreset: size];
        if can {
            let _: () = msg_send![&*session, setSessionPreset: size];
        }
        let out: Retained<AnyObject> = msg_send![class(c"AVCaptureVideoDataOutput")?, new];
        let key = (*part(PIXELS, c"kCVPixelBufferPixelFormatTypeKey")?.cast::<*const NSString>()).as_ref().ok_or("macOS lacks a name")?;
        let kind = NSDictionary::from_slices(&[key], &[&*NSNumber::new_u32(u32::from_be_bytes(*b"BGRA"))]);
        let _: () = msg_send![&*out, setVideoSettings: &*kind];
        let _: () = msg_send![&*out, setAlwaysDiscardsLateVideoFrames: true];
        let newest = Newest::default();
        let looker = Looker::alloc().set_ivars(newest.clone());
        let looker: Retained<Looker> = msg_send![super(looker), init];
        let queue = dispatch_queue_create(c"jie.camera".as_ptr(), null());
        let _: () = msg_send![&*out, setSampleBufferDelegate: &*looker, queue: queue];
        let (one, two): (bool, bool) = (msg_send![&*session, canAddInput: &*input], msg_send![&*session, canAddOutput: &*out]);
        if !one || !two {
            return Err(busy.into());
        }
        let _: () = msg_send![&*session, addInput: &*input];
        let _: () = msg_send![&*session, addOutput: &*out];
        let _: () = msg_send![&*session, startRunning];
        Ok(Box::new(Cam { newest, _all: [session, input, out], _looker: looker }))
    }
}

impl Lens for Cam {
    fn look(&mut self) -> Result<Image> {
        let (m, c) = &*self.newest;
        let (mut g, _) = c.wait_timeout_while(m.lock().unwrap(), Duration::from_secs(8), |i| i.is_none()).unwrap();
        g.take().ok_or_else(|| tr("摄像头没有送来画面", "The camera sends no picture").into())
    }
}
