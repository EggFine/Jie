//! What screen readers on Windows ask for: UI Automation. Its library is loaded once somebody
//! asks, and every question comes in on the thread with the windows.
#![allow(non_upper_case_globals, clippy::missing_transmute_annotations)]

use super::told::{News, Place, Told, name};
use super::win::push;
use super::{Event, Spoken, WinId};
use jie_core::geom::{Rect, pt};
use jie_core::stops::{Kind, Stop};
use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::*;
use windows_core::{BOOL, BSTR, Error, HRESULT, IUnknown, Interface, PCSTR, PCWSTR, implement, w};

type Ptr = *mut c_void;

/// The few calls into the library.
#[derive(Clone, Copy)]
struct Lib {
    give: unsafe extern "system" fn(HWND, WPARAM, LPARAM, Ptr) -> LRESULT,
    host: unsafe extern "system" fn(HWND, *mut Option<IRawElementProviderSimple>) -> HRESULT,
    event: unsafe extern "system" fn(Ptr, UIA_EVENT_ID) -> HRESULT,
    changed: unsafe extern "system" fn(Ptr, UIA_PROPERTY_ID, ManuallyDrop<VARIANT>, ManuallyDrop<VARIANT>) -> HRESULT,
    other: unsafe extern "system" fn(Ptr, StructureChangeType, *mut i32, i32) -> HRESULT,
    /// Windows 10 has this since 2017.
    notify: Option<unsafe extern "system" fn(Ptr, NotificationKind, NotificationProcessing, Ptr, Ptr) -> HRESULT>,
}

impl Lib {
    fn load() -> Option<Lib> {
        unsafe {
            let m = LoadLibraryW(w!("uiautomationcore.dll")).ok()?;
            let part = |n: &std::ffi::CStr| GetProcAddress(m, PCSTR(n.as_ptr().cast()));
            // What each of them takes is written down in the system's own headers.
            Some(Lib {
                give: std::mem::transmute(part(c"UiaReturnRawElementProvider")?),
                host: std::mem::transmute(part(c"UiaHostProviderFromHwnd")?),
                event: std::mem::transmute(part(c"UiaRaiseAutomationEvent")?),
                changed: std::mem::transmute(part(c"UiaRaiseAutomationPropertyChangedEvent")?),
                other: std::mem::transmute(part(c"UiaRaiseStructureChangedEvent")?),
                notify: part(c"UiaRaiseNotificationEvent").map(|f| std::mem::transmute(f)),
            })
        }
    }
}

thread_local! {
    static LIB: RefCell<Option<Lib>> = const { RefCell::new(None) };
    static TOLD: RefCell<Told> = RefCell::default();
}

fn lib() -> Option<Lib> {
    LIB.with(|l| *l.borrow())
}

pub fn wanted() -> bool {
    lib().is_some()
}

fn stop<T>(at: Place, f: impl FnOnce(&Stop) -> T) -> windows_core::Result<T> {
    TOLD.with(|t| t.borrow().stop(at).map(f)).ok_or(Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32)))
}

fn place(w: WinId) -> Option<(u32, Rect, usize)> {
    TOLD.with(|t| t.borrow().window(w).map(|w| (w.set, w.is.r, w.is.stops.len())))
}

fn hwnd(w: WinId) -> HWND {
    HWND(w as usize as *mut c_void)
}

/// "There is none", which is no mistake.
fn none<T>() -> windows_core::Result<T> {
    Err(Error::empty())
}

/// A window asks, or is told, by its handle.
pub fn asked(h: HWND, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    // The number comes in either width.
    if lp.0 as i32 != UiaRootObjectId {
        return None;
    }
    if !wanted() {
        LIB.with(|l| *l.borrow_mut() = Lib::load());
        // So that it is told what there is.
        push(Event::Wake);
    }
    let all: IRawElementProviderSimple = Whole(h.0 as usize as WinId).into();
    Some(unsafe { (lib()?.give)(h, wp, lp, all.as_raw()) })
}

/// The window goes: whoever held on to it lets go.
pub fn closed(h: HWND) {
    if let Some(l) = lib() {
        unsafe { (l.give)(h, WPARAM(0), LPARAM(0), std::ptr::null_mut()) };
    }
}

pub fn describe(all: Vec<Spoken>) {
    let news = TOLD.with(|t| t.borrow_mut().update(all));
    // Telling makes them ask back at once, so nothing may be borrowed here.
    let Some(l) = lib() else { return };
    let part = |p: Place| IRawElementProviderSimple::from(Part(p));
    let whole = |w: WinId| IRawElementProviderSimple::from(Whole(w));
    // They only look at the values, which are still ours afterwards.
    let changed = |p: Place, id, was: VARIANT, now: VARIANT| unsafe {
        (l.changed)(part(p).as_raw(), id, std::mem::transmute_copy(&was), std::mem::transmute_copy(&now))
    };
    let none = VARIANT::default;
    for n in news {
        unsafe {
            let _ = match n {
                News::Gone(..) => HRESULT(0),
                News::Open(w) | News::Other(w) => (l.other)(whole(w).as_raw(), StructureChangeType_ChildrenInvalidated, std::ptr::null_mut(), 0),
                News::Name(p) => {
                    let v = stop(p, |s| VARIANT::from(BSTR::from(name(s)))).unwrap_or_default();
                    changed(p, UIA_NamePropertyId, none(), v)
                }
                News::Mark(p) => match stop(p, |s| (s.kind, s.on)) {
                    Ok((Kind::Toggle, on)) => {
                        let v = |on: bool| VARIANT::from(on as i32);
                        changed(p, UIA_ToggleToggleStatePropertyId, v(!on), v(on))
                    }
                    Ok((_, true)) => (l.event)(part(p).as_raw(), UIA_SelectionItem_ElementSelectedEventId),
                    _ => HRESULT(0),
                },
                News::Slid(p) => {
                    let v = stop(p, |s| VARIANT::from(along(s))).unwrap_or_default();
                    changed(p, UIA_RangeValueValuePropertyId, none(), v)
                }
                News::Typed(p, was) => {
                    let v = stop(p, |s| VARIANT::from(BSTR::from(&*s.value))).unwrap_or_default();
                    changed(p, UIA_ValueValuePropertyId, VARIANT::from(BSTR::from(was)), v)
                }
                News::Focus(_, Some(p)) => (l.event)(part(p).as_raw(), UIA_AutomationFocusChangedEventId),
                News::Focus(..) => HRESULT(0),
            };
        }
    }
}

pub fn announce(words: &str) {
    let w = TOLD.with(|t| t.borrow().wins.last().map(|w| w.is.win));
    let (Some(w), Some(say)) = (w, lib().and_then(|l| l.notify)) else { return };
    let (at, words, of) = (IRawElementProviderSimple::from(Whole(w)), BSTR::from(words), BSTR::from("jie"));
    unsafe {
        let _ =
            say(at.as_raw(), NotificationKind_ActionCompleted, NotificationProcessing_ImportantMostRecent, words.as_ptr() as Ptr, of.as_ptr() as Ptr);
    }
}

/// How far along a slider is, out of a hundred.
fn along(s: &Stop) -> f64 {
    s.track.map_or(0.0, |t| (t.2 as f64 * 100.0).round())
}

fn box_of(r: Rect) -> UiaRect {
    UiaRect { left: r.x as f64, top: r.y as f64, width: r.w as f64, height: r.h as f64 }
}

const OPTIONS: ProviderOptions = ProviderOptions(ProviderOptions_ServerSideProvider.0 | ProviderOptions_UseComThreading.0);

// ---- a window ----------------------------------------------------------------------------

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot)]
struct Whole(WinId);

impl Whole {
    fn child(&self, n: usize) -> windows_core::Result<IRawElementProviderFragment> {
        match place(self.0) {
            Some((set, _, len)) if n < len => Ok(Part((self.0, set, n)).into()),
            _ => none(),
        }
    }
}

impl IRawElementProviderSimple_Impl for Whole_Impl {
    fn ProviderOptions(&self) -> windows_core::Result<ProviderOptions> {
        Ok(OPTIONS)
    }

    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> windows_core::Result<IUnknown> {
        none()
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> windows_core::Result<VARIANT> {
        Ok(match id {
            UIA_ControlTypePropertyId => VARIANT::from(UIA_WindowControlTypeId.0),
            UIA_NamePropertyId => {
                let title = TOLD.with(|t| t.borrow().window(self.0).map(|w| w.is.title));
                VARIANT::from(BSTR::from(title.unwrap_or("Jie")))
            }
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => VARIANT::from(true),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> windows_core::Result<IRawElementProviderSimple> {
        let mut host = None;
        let Some(l) = lib() else { return none() };
        unsafe { (l.host)(hwnd(self.0), &mut host).ok()? };
        host.ok_or_else(Error::empty)
    }
}

impl IRawElementProviderFragment_Impl for Whole_Impl {
    fn Navigate(&self, to: NavigateDirection) -> windows_core::Result<IRawElementProviderFragment> {
        match to {
            NavigateDirection_FirstChild => self.child(0),
            NavigateDirection_LastChild => self.child(place(self.0).map_or(0, |p| p.2).wrapping_sub(1)),
            _ => none(),
        }
    }

    fn GetRuntimeId(&self) -> windows_core::Result<*mut SAFEARRAY> {
        none()
    }

    fn BoundingRectangle(&self) -> windows_core::Result<UiaRect> {
        Ok(box_of(place(self.0).map_or(Rect::EMPTY, |p| p.1)))
    }

    fn GetEmbeddedFragmentRoots(&self) -> windows_core::Result<*mut SAFEARRAY> {
        none()
    }

    fn SetFocus(&self) -> windows_core::Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> windows_core::Result<IRawElementProviderFragmentRoot> {
        Ok(Whole(self.0).into())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Whole_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> windows_core::Result<IRawElementProviderFragment> {
        let p = pt(x as i32, y as i32);
        let hit = TOLD.with(|t| {
            let t = t.borrow();
            let w = t.window(self.0)?;
            let under = w.is.stops.iter().enumerate().filter(|(_, s)| s.r.contains(p));
            Some((self.0, w.set, under.min_by_key(|(_, s)| s.r.area())?.0))
        });
        Ok(hit.map_or_else(|| Whole(self.0).into(), |p| Part(p).into()))
    }

    fn GetFocus(&self) -> windows_core::Result<IRawElementProviderFragment> {
        match TOLD.with(|t| t.borrow().focus).filter(|p| p.0 == self.0) {
            Some(p) => Ok(Part(p).into()),
            None => none(),
        }
    }
}

// ---- what is in it -----------------------------------------------------------------------

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    IToggleProvider,
    ISelectionItemProvider,
    IRangeValueProvider,
    IValueProvider
)]
struct Part(Place);

impl Part {
    fn press(&self) -> windows_core::Result<()> {
        stop(self.0, |_| ())?;
        push(Event::Reach(self.0.0, self.0.2, true));
        Ok(())
    }
}

impl IRawElementProviderSimple_Impl for Part_Impl {
    fn ProviderOptions(&self) -> windows_core::Result<ProviderOptions> {
        Ok(OPTIONS)
    }

    fn GetPatternProvider(&self, id: UIA_PATTERN_ID) -> windows_core::Result<IUnknown> {
        let (kind, slides) = stop(self.0, |s| (s.kind, s.track.is_some()))?;
        let has = match id {
            UIA_InvokePatternId => matches!(kind, Kind::Button | Kind::Drop | Kind::Tab | Kind::Row | Kind::Picture),
            UIA_TogglePatternId => kind == Kind::Toggle,
            UIA_SelectionItemPatternId => matches!(kind, Kind::Choice | Kind::Tab | Kind::Row | Kind::Picture),
            UIA_RangeValuePatternId => slides,
            UIA_ValuePatternId => matches!(kind, Kind::Field | Kind::Drop) || kind == Kind::Slider && !slides,
            _ => false,
        };
        if has { IRawElementProviderSimple::from(Part(self.0)).cast() } else { none() }
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> windows_core::Result<VARIANT> {
        stop(self.0, |s| {
            let word = |t: &str| VARIANT::from(BSTR::from(t));
            match id {
                UIA_ControlTypePropertyId => VARIANT::from(
                    match s.kind {
                        Kind::Text => UIA_TextControlTypeId,
                        Kind::Button => UIA_ButtonControlTypeId,
                        Kind::Toggle => UIA_CheckBoxControlTypeId,
                        Kind::Choice => UIA_RadioButtonControlTypeId,
                        Kind::Field => UIA_EditControlTypeId,
                        Kind::Slider => UIA_SliderControlTypeId,
                        Kind::Drop => UIA_ComboBoxControlTypeId,
                        Kind::Tab => UIA_TabItemControlTypeId,
                        Kind::Row => UIA_ListItemControlTypeId,
                        Kind::Picture => UIA_ImageControlTypeId,
                    }
                    .0,
                ),
                UIA_NamePropertyId => word(&name(s)),
                UIA_HelpTextPropertyId if !s.help.is_empty() => word(&s.help),
                UIA_IsEnabledPropertyId => VARIANT::from(!s.off),
                UIA_IsKeyboardFocusablePropertyId => VARIANT::from(s.kind != Kind::Text && !s.off),
                UIA_HasKeyboardFocusPropertyId => VARIANT::from(TOLD.with(|t| t.borrow().focus == Some(self.0))),
                UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => VARIANT::from(true),
                _ => VARIANT::default(),
            }
        })
    }

    fn HostRawElementProvider(&self) -> windows_core::Result<IRawElementProviderSimple> {
        none()
    }
}

impl IRawElementProviderFragment_Impl for Part_Impl {
    fn Navigate(&self, to: NavigateDirection) -> windows_core::Result<IRawElementProviderFragment> {
        let (w, set, n) = self.0;
        let n = match to {
            NavigateDirection_Parent => return Ok(Whole(w).into()),
            NavigateDirection_NextSibling => n + 1,
            NavigateDirection_PreviousSibling => n.wrapping_sub(1),
            _ => return none(),
        };
        if stop((w, set, n), |_| ()).is_ok() { Ok(Part((w, set, n)).into()) } else { none() }
    }

    fn GetRuntimeId(&self) -> windows_core::Result<*mut SAFEARRAY> {
        let id = [UiaAppendRuntimeId as i32, self.0.1 as i32, self.0.2 as i32];
        unsafe {
            let a = SafeArrayCreateVector(VT_I4, 0, id.len() as u32);
            for (n, v) in id.iter().enumerate() {
                SafeArrayPutElement(a, &(n as i32), (v as *const i32).cast())?;
            }
            Ok(a)
        }
    }

    fn BoundingRectangle(&self) -> windows_core::Result<UiaRect> {
        stop(self.0, |s| box_of(s.r))
    }

    fn GetEmbeddedFragmentRoots(&self) -> windows_core::Result<*mut SAFEARRAY> {
        none()
    }

    fn SetFocus(&self) -> windows_core::Result<()> {
        push(Event::Reach(self.0.0, self.0.2, false));
        Ok(())
    }

    fn FragmentRoot(&self) -> windows_core::Result<IRawElementProviderFragmentRoot> {
        Ok(Whole(self.0.0).into())
    }
}

impl IInvokeProvider_Impl for Part_Impl {
    fn Invoke(&self) -> windows_core::Result<()> {
        self.press()
    }
}

impl IToggleProvider_Impl for Part_Impl {
    fn Toggle(&self) -> windows_core::Result<()> {
        self.press()
    }

    fn ToggleState(&self) -> windows_core::Result<ToggleState> {
        stop(self.0, |s| ToggleState(s.on as i32))
    }
}

impl ISelectionItemProvider_Impl for Part_Impl {
    fn Select(&self) -> windows_core::Result<()> {
        self.press()
    }

    fn AddToSelection(&self) -> windows_core::Result<()> {
        self.press()
    }

    fn RemoveFromSelection(&self) -> windows_core::Result<()> {
        Ok(())
    }

    fn IsSelected(&self) -> windows_core::Result<BOOL> {
        stop(self.0, |s| s.on.into())
    }

    fn SelectionContainer(&self) -> windows_core::Result<IRawElementProviderSimple> {
        none()
    }
}

impl IRangeValueProvider_Impl for Part_Impl {
    fn SetValue(&self, v: f64) -> windows_core::Result<()> {
        push(Event::Slide(self.0.0, self.0.2, v as f32 / 100.0));
        Ok(())
    }

    fn Value(&self) -> windows_core::Result<f64> {
        stop(self.0, along)
    }

    fn IsReadOnly(&self) -> windows_core::Result<BOOL> {
        stop(self.0, |s| s.off.into())
    }

    fn Maximum(&self) -> windows_core::Result<f64> {
        Ok(100.0)
    }

    fn Minimum(&self) -> windows_core::Result<f64> {
        Ok(0.0)
    }

    fn LargeChange(&self) -> windows_core::Result<f64> {
        Ok(10.0)
    }

    fn SmallChange(&self) -> windows_core::Result<f64> {
        Ok(5.0)
    }
}

impl IValueProvider_Impl for Part_Impl {
    fn SetValue(&self, _: &PCWSTR) -> windows_core::Result<()> {
        // It is typed in with the keys.
        Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)))
    }

    fn Value(&self) -> windows_core::Result<BSTR> {
        stop(self.0, |s| BSTR::from(&*s.value))
    }

    fn IsReadOnly(&self) -> windows_core::Result<BOOL> {
        stop(self.0, |s| (s.kind != Kind::Field).into())
    }
}
