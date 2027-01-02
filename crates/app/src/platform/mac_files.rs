//! Files on macOS: every kind of picture the system reads and writes, dragging them out,
//! sharing them, and what other programs send to Jie.

use super::*;
use jie_core::formats::Format;
use objc2_core_foundation::{CFBoolean, CFData, CFMutableData, CFURL};
use objc2_image_io::*;

fn url(f: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&f.to_string_lossy()))
}

/// Any picture the system has a reader for.
pub fn decode(f: &Path) -> Result<Image> {
    let bad = || tr("打不开这个文件", "This file cannot be opened");
    unsafe {
        let at = CFURL::from_file_path(f).ok_or_else(bad)?;
        let src = CGImageSource::with_url(&at, None).ok_or_else(bad)?;
        let img = src.image_at_index(0, None).ok_or_else(bad)?;
        // Cameras store which side is up instead of turning the picture.
        let about = src.properties_at_index(0, None);
        let about: Option<&CFDictionary<CFString, CFType>> = about.as_deref().map(|d| d.cast_unchecked());
        let side = about.and_then(|d| d.get(kCGImagePropertyOrientation)).and_then(|v| v.downcast::<CFNumber>().ok()).and_then(|n| n.as_i64());
        let (w, h) = (CGImage::width(Some(&img)), CGImage::height(Some(&img)));
        if w * h == 0 || w * h > 1 << 29 {
            return Err(bad().into());
        }
        Ok(pixels(&img, w as i32, h as i32)?.upright(side.unwrap_or(1) as u16))
    }
}

/// HEIC everywhere, AVIF from macOS 14 on.
pub fn encode(img: &Image, glow: Option<&Image>, f: Format) -> Result<Vec<u8>> {
    let none = || tr("这个系统写不了这种格式", "this system does not write that format");
    let kind = CFString::from_static_str(if f == Format::Avif { "public.avif" } else { "public.heic" });
    unsafe {
        let pic = borrowed_image(&img.px, img.w, img.h).ok_or("no picture")?;
        let out = CFMutableData::new(None, 0).ok_or("no memory")?;
        let to = CGImageDestination::with_data(&out, &kind, 1, None).ok_or_else(none)?;
        let good = CFNumber::new_f64(0.9);
        let how = CFDictionary::from_slices(&[kCGImageDestinationLossyCompressionQuality], &[&*good]);
        // The system moves the light from one kind of file into the other.
        let bright = glow.filter(|_| f == Format::Heic).and_then(|g| jie_core::glow::encode(img, g, 98).ok());
        let bright = bright.and_then(|d| CGImageSource::with_data(&CFData::from_bytes(&d), None));
        match bright {
            Some(from) => {
                let keep: [&CFString; 2] = [kCGImageDestinationLossyCompressionQuality, kCGImageDestinationPreserveGainMap];
                let how = CFDictionary::<CFString, CFType>::from_slices(&keep, &[&**good, &**CFBoolean::new(true)]);
                to.add_image_from_source(&from, 0, Some(how.as_opaque()));
            }
            None => to.add_image(&pic, Some(how.as_opaque())),
        }
        if to.finalize() { Ok(out.to_vec()) } else { Err(none().into()) }
    }
}

/// Only trying tells: some are listed without the part that does the work.
pub fn can_encode() -> Vec<Format> {
    let small = Image::filled(64, 64, 0xFF336699);
    [Format::Heic, Format::Avif].into_iter().filter(|f| encode(&small, None, *f).is_ok_and(|d| !d.is_empty())).collect()
}

pub fn picture(img: &Image) -> Option<Retained<NSImage>> {
    let d = encode_png(img, Effort::Instant).ok()?;
    NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&d))
}

/// Begin to carry a file with the pointer, which is pressed on this view.
pub(super) fn drag(view: &View, press: &NSEvent, f: &Path, small: &Image, scale: f64) -> Option<()> {
    let at = view.convertPoint_fromView(press.locationInWindow(), None);
    let size = NSSize::new(small.w as f64 / scale, small.h as f64 / scale);
    let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), ProtocolObject::from_ref(&*url(f)));
    let pic = picture(small)?;
    pic.setSize(size);
    let frame = NSRect::new(NSPoint::new(at.x - size.width / 2.0, at.y - size.height / 2.0), size);
    unsafe { item.setDraggingFrame_contents(frame, Some(&pic)) };
    view.beginDraggingSessionWithItems_event_source(&NSArray::from_slice(&[&*item]), press, ProtocolObject::from_ref(view));
    Some(())
}

/// The system's own menu for sharing, beside a window.
pub(super) fn share(view: &View, f: &Path) -> Retained<NSSharingServicePicker> {
    unsafe {
        let all: Retained<NSArray> = NSArray::from_retained_slice(&[Retained::into_super(Retained::into_super(url(f)))]);
        let p = NSSharingServicePicker::initWithItems(NSSharingServicePicker::alloc(), &all);
        p.showRelativeToRect_ofView_preferredEdge(view.bounds(), view, NSRectEdge::MinY);
        p
    }
}

pub fn open(f: &Path) {
    NSWorkspace::sharedWorkspace().openURL(&url(f));
}

pub fn wallpaper(mtm: MainThreadMarker) -> Option<PathBuf> {
    let u = NSWorkspace::sharedWorkspace().desktopImageURLForScreen(&*NSScreen::mainScreen(mtm)?)?;
    Some(PathBuf::from(u.path()?.to_string())).filter(|p| p.is_file())
}

/// Files that were copied in Finder.
pub fn put_file(p: &NSPasteboard, f: &Path) -> bool {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&f.display().to_string()));
    url.absoluteString().is_some_and(|s| unsafe { p.setString_forType(&s, NSPasteboardTypeFileURL) })
}

pub fn copied_file(p: &NSPasteboard) -> Option<PathBuf> {
    let s = unsafe { p.stringForType(NSPasteboardTypeFileURL) }?;
    Some(PathBuf::from(NSURL::URLWithString(&s)?.path()?.to_string()))
}

define_class!(
    // SAFETY: NSObject has no rules for subclasses.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "JieDelegate"]
    pub struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        // "Open with Jie", and jie:// addresses.
        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _: &NSApplication, urls: &NSArray<NSURL>) {
            for u in urls.iter() {
                let words = if u.isFileURL() { u.path().map(|p| vec!["edit".into(), p.to_string()]) } else { u.absoluteString().map(|a| vec![a.to_string()]) };
                if let Some(w) = words {
                    push(Event::Command(w));
                }
            }
        }

        // Started again from Finder while it runs.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn again(&self, _: &NSApplication, _: bool) -> bool {
            push(Event::Command(vec!["open".into()]));
            false
        }
    }

    impl Delegate {
        // The row in Finder's menu of services.
        #[unsafe(method(readText:userData:error:))]
        fn read_text(&self, p: &NSPasteboard, _: Option<&NSString>, _: *mut *mut NSString) {
            if let Some(f) = copied_file(p) {
                push(Event::Command(vec!["ocr".into(), f.display().to_string()]));
            }
        }
    }
);

impl Delegate {
    pub fn new(mtm: MainThreadMarker) -> Retained<Delegate> {
        unsafe { msg_send![super(Delegate::alloc(mtm).set_ivars(())), init] }
    }
}

/// The system's own screenshot keys: ⌘⇧3, ⌘⇧4 and ⌘⇧5, by the numbers it has for them.
pub const SYSTEM_KEYS: [(i32, char); 3] = [(28, '3'), (30, '4'), (184, '5')];

/// Keep the system from taking a key, or give it back the way the person had set it. This
/// lasts until they log out, so nothing stays changed behind their back.
pub fn system_key(id: i32, taken: bool) {
    let on = !taken && {
        let all = NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(ns_string!("com.apple.symbolichotkeys")));
        let all = all.and_then(|d| d.dictionaryForKey(ns_string!("AppleSymbolicHotKeys")));
        let one = all.and_then(|d| d.objectForKey(&NSString::from_str(&id.to_string())));
        let set = one
            .and_then(|o| o.downcast::<NSDictionary>().ok())
            .and_then(|d| unsafe { d.cast_unchecked::<NSString, AnyObject>() }.objectForKey(ns_string!("enabled")));
        set.and_then(|v| v.downcast::<NSNumber>().ok()).is_none_or(|n| n.boolValue())
    };
    unsafe {
        let f = libc::dlsym(libc::RTLD_DEFAULT, c"CGSSetSymbolicHotKeyEnabled".as_ptr());
        if !f.is_null() {
            let f: extern "C" fn(i32, bool) -> i32 = std::mem::transmute(f);
            f(id, on);
        }
    }
}
