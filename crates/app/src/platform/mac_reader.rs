//! What VoiceOver and others that read the screen are told of: one object of the system's own
//! kind for everything in a window, kept as long as somebody asks.

use super::mac::{on_screen, push};
use super::told::{News, Place, Told, name};
use super::{Event, Spoken, WinId};
use jie_core::stops::{Kind, Stop};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSPoint, NSString};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

define_class!(
    // SAFETY: NSAccessibilityElement may be subclassed, and only answers what it is asked.
    #[unsafe(super(NSAccessibilityElement))]
    #[name = "JieStop"]
    #[ivars = Place]
    pub struct Part;

    impl Part {
        #[unsafe(method(accessibilityPerformPress))]
        fn press(&self) -> bool {
            self.reach(true)
        }

        #[unsafe(method(accessibilityPerformIncrement))]
        fn more(&self) -> bool {
            self.slide(0.05)
        }

        #[unsafe(method(accessibilityPerformDecrement))]
        fn less(&self) -> bool {
            self.slide(-0.05)
        }

        #[unsafe(method(setAccessibilityFocused:))]
        fn focus(&self, on: bool) {
            if on {
                self.reach(false);
            }
        }

        #[unsafe(method(isAccessibilityFocused))]
        fn has_focus(&self) -> bool {
            SEEN.with(|s| s.borrow().told.focus == Some(*self.ivars()))
        }
    }
);

impl Part {
    fn new(at: Place) -> Retained<Part> {
        let this = Part::alloc().set_ivars(at);
        unsafe { msg_send![super(this), init] }
    }

    fn reach(&self, press: bool) -> bool {
        let (w, _, n) = *self.ivars();
        push(Event::Reach(w, n, press));
        true
    }

    fn slide(&self, by: f32) -> bool {
        let (w, _, n) = *self.ivars();
        let now = SEEN.with(|s| s.borrow().told.stop(*self.ivars()).and_then(|s| s.track));
        now.is_some_and(|t| {
            push(Event::Slide(w, n, t.2 + by));
            true
        })
    }

    /// What the system keeps and answers by itself.
    fn dress(&self, s: &Stop, view: &NSView) {
        let word = |t: &str| NSString::from_str(t);
        let (role, sub) = unsafe {
            match s.kind {
                Kind::Text => (NSAccessibilityStaticTextRole, None),
                Kind::Button | Kind::Row => (NSAccessibilityButtonRole, None),
                Kind::Toggle => (NSAccessibilityCheckBoxRole, None),
                Kind::Choice => (NSAccessibilityRadioButtonRole, None),
                Kind::Tab => (NSAccessibilityRadioButtonRole, Some(NSAccessibilityTabButtonSubrole)),
                Kind::Field => (NSAccessibilityTextFieldRole, None),
                Kind::Slider => (NSAccessibilitySliderRole, None),
                Kind::Drop => (NSAccessibilityPopUpButtonRole, None),
                Kind::Picture => (NSAccessibilityImageRole, None),
            }
        };
        let number = |v: f64| Retained::into_super(Retained::into_super(NSNumber::new_f64(v)));
        let text = |t: &str| Retained::into_super(word(t));
        let value = match s.kind {
            Kind::Toggle | Kind::Choice | Kind::Tab => Some(Retained::into_super(number(s.on as i32 as f64))),
            Kind::Slider if s.track.is_some() => Some(Retained::into_super(number((s.track.unwrap().2 as f64 * 100.0).round()))),
            Kind::Field | Kind::Drop | Kind::Slider => Some(Retained::into_super(text(&s.value))),
            // Words to be read are what this is, not what it is called.
            Kind::Text => Some(Retained::into_super(text(&name(s)))),
            _ => None,
        };
        let label = if s.kind == Kind::Text { String::new() } else { name(s) };
        unsafe {
            let _: () = msg_send![self, setAccessibilityParent: view];
            let _: () = msg_send![self, setAccessibilityRole: role];
            let _: () = msg_send![self, setAccessibilitySubrole: sub];
            let _: () = msg_send![self, setAccessibilityLabel: &*word(&label)];
            let _: () = msg_send![self, setAccessibilityHelp: &*word(&s.help)];
            let _: () = msg_send![self, setAccessibilityValue: value.as_deref()];
            let _: () = msg_send![self, setAccessibilityEnabled: !s.off];
            let _: () = msg_send![self, setAccessibilitySelected: s.on];
            let _: () = msg_send![self, setAccessibilityFrame: on_screen(s.r)];
            if s.track.is_some() {
                let _: () = msg_send![self, setAccessibilityMinValue: &*number(0.0)];
                let _: () = msg_send![self, setAccessibilityMaxValue: &*number(100.0)];
            }
        }
    }
}

#[derive(Default)]
struct Seen {
    told: Told,
    parts: HashMap<WinId, (u32, Vec<Retained<Part>>)>,
}

thread_local! {
    static SEEN: RefCell<Seen> = RefCell::default();
    static ASKED: Cell<bool> = const { Cell::new(false) };
}

pub fn wanted() -> bool {
    ASKED.get() || NSWorkspace::sharedWorkspace().isVoiceOverEnabled()
}

/// Somebody looks into a window for the first time: it has to be told what there is.
fn asked() {
    if !ASKED.replace(true) {
        push(Event::Wake);
    }
}

pub fn children(w: WinId) -> Retained<NSArray> {
    asked();
    SEEN.with(|s| {
        let all: Vec<Retained<AnyObject>> = s.borrow().parts.get(&w).map_or(Vec::new(), |p| p.1.iter().cloned().map(Into::into).collect());
        NSArray::from_retained_slice(&all)
    })
}

pub fn focused(w: WinId) -> Option<Retained<Part>> {
    asked();
    SEEN.with(|s| {
        let s = s.borrow();
        let at = s.told.focus.filter(|p| p.0 == w)?;
        s.parts.get(&w)?.1.get(at.2).cloned()
    })
}

/// The smallest thing at this point, counted the way the system does.
pub fn hit(w: WinId, p: NSPoint) -> Option<Retained<Part>> {
    asked();
    let inside = |r: objc2_foundation::NSRect| {
        (r.origin.x..r.origin.x + r.size.width).contains(&p.x) && (r.origin.y..r.origin.y + r.size.height).contains(&p.y)
    };
    SEEN.with(|s| {
        let s = s.borrow();
        let stops = &s.told.window(w)?.is.stops;
        let under = stops.iter().enumerate().filter(|(_, s)| inside(on_screen(s.r)));
        s.parts.get(&w)?.1.get(under.min_by_key(|(_, s)| s.r.area())?.0).cloned()
    })
}

pub fn describe(all: Vec<Spoken>, view: impl Fn(WinId) -> Option<(Retained<NSPanel>, Retained<NSView>)>) {
    let news = SEEN.with(|s| {
        let s = &mut *s.borrow_mut();
        let news = s.told.update(all);
        s.parts.retain(|w, _| s.told.wins.iter().any(|x| x.is.win == *w));
        for w in &s.told.wins {
            let (win, Some((panel, view))) = (w.is.win, view(w.is.win)) else { continue };
            let old = s.parts.get(&win).is_some_and(|p| p.0 == w.set);
            if !old {
                let new = (0..w.is.stops.len()).map(|n| Part::new((win, w.set, n))).collect();
                s.parts.insert(win, (w.set, new));
                panel.setTitle(&NSString::from_str(w.is.title));
                let _: () = unsafe { msg_send![&panel, setAccessibilitySubrole: NSAccessibilityDialogSubrole] };
            }
            for (p, stop) in s.parts[&win].1.iter().zip(&w.is.stops) {
                p.dress(stop, &view);
            }
        }
        news
    });
    // Told of it, they ask back at once, so nothing may be borrowed here.
    let part = |p: Place| SEEN.with(|s| s.borrow().parts.get(&p.0).and_then(|w| w.1.get(p.2).cloned()));
    let say = |e: &AnyObject, what: &NSAccessibilityNotificationName| unsafe { NSAccessibilityPostNotification(e, what) };
    for n in news {
        unsafe {
            match n {
                News::Open(w) | News::Other(w) => {
                    if let Some((_, v)) = view(w) {
                        say(&v, NSAccessibilityLayoutChangedNotification);
                    }
                }
                News::Name(p) => part(p).iter().for_each(|e| say(e, NSAccessibilityTitleChangedNotification)),
                News::Mark(p) | News::Slid(p) | News::Typed(p, _) => {
                    part(p).iter().for_each(|e| say(e, NSAccessibilityValueChangedNotification));
                }
                News::Focus(_, Some(p)) => part(p).iter().for_each(|e| say(e, NSAccessibilityFocusedUIElementChangedNotification)),
                _ => {}
            }
        }
    }
}

pub fn announce(win: &AnyObject, words: &str) {
    unsafe {
        let (text, high) = (NSString::from_str(words), NSNumber::new_isize(NSAccessibilityPriorityLevel::High.0));
        let info = NSDictionary::<NSString, AnyObject>::from_slices(&[NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey], &[&*text, &*high]);
        NSAccessibilityPostNotificationWithUserInfo(win, NSAccessibilityAnnouncementRequestedNotification, Some(&info));
    }
}
