//! X11: speaks the protocol itself, needs no X library installed.

use super::linux::{self, Clip, Hub};
use super::{Backend, Capture, Event, Paint, Result, Role, Skip, WinId};
use crate::app::{App, Ask};
use jie_core::canvas::Canvas;
use jie_core::codec::{Effort, decode_png, encode_png};
use jie_core::config::Hotkey;
use jie_core::editor::Shot;
use jie_core::geom::{Point, Rect, pt, rect};
use jie_core::image::Image;
use jie_core::input::{Button, Cursor, Input, Key, Mods, WinInfo};
use std::collections::HashMap;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xfixes;
use x11rb::protocol::xproto::{self, *};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use xim::x11rb::X11rbClient;
use xim::{AttributeName, Client as _, ClientError, ClientHandler, InputStyle};

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        CLIPBOARD, TARGETS, INCR, UTF8_STRING, ATOM,
        PNG: b"image/png",
        TEXT8: b"text/plain;charset=utf-8",
        JIE_CLIP,
        _NET_CLIENT_LIST_STACKING, _NET_FRAME_EXTENTS, _GTK_FRAME_EXTENTS, _NET_WM_NAME,
        _NET_WM_WINDOW_TYPE, _NET_WM_WINDOW_TYPE_DIALOG, _NET_WM_WINDOW_OPACITY,
        _MOTIF_WM_HINTS, WM_PROTOCOLS, WM_DELETE_WINDOW, _NET_WM_ICON,
        _NET_WM_WINDOW_TYPE_DESKTOP, _XROOTPMAP_ID,
        XdndAware, XdndSelection, XdndEnter, XdndPosition, XdndStatus, XdndLeave, XdndDrop, XdndFinished,
        XdndActionCopy,
        URIS: b"text/uri-list",
        GNOME: b"x-special/gnome-copied-files",
    }
}

const T_GRAB: u32 = u32::MAX;

/// Memory shared with the X server, or plain memory when it can't share.
struct Pixels {
    ptr: *mut u32,
    len: usize,
    seg: Option<shm::Seg>,
    _own: Vec<u32>,
}

impl Pixels {
    fn new(conn: &RustConnection, len: usize) -> Pixels {
        Pixels::shared(conn, len).unwrap_or_else(|| {
            let mut own = vec![0u32; len];
            Pixels { ptr: own.as_mut_ptr(), len, seg: None, _own: own }
        })
    }

    fn shared(conn: &RustConnection, len: usize) -> Option<Pixels> {
        let v = conn.shm_query_version().ok()?.reply().ok()?;
        if (v.major_version, v.minor_version) < (1, 2) {
            return None;
        }
        unsafe {
            let fd = libc::memfd_create(c"jie".as_ptr(), libc::MFD_CLOEXEC);
            if fd < 0 || libc::ftruncate(fd, (len * 4) as libc::off_t) < 0 {
                return None;
            }
            let fd = OwnedFd::from_raw_fd(fd);
            let p = libc::mmap(std::ptr::null_mut(), len * 4, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd.as_raw_fd(), 0);
            if p == libc::MAP_FAILED {
                return None;
            }
            let seg = conn.generate_id().ok()?;
            let ok = conn.shm_attach_fd(seg, fd, false).ok().and_then(|c| c.check().ok()).is_some();
            if !ok {
                libc::munmap(p, len * 4);
                return None;
            }
            Some(Pixels { ptr: p.cast(), len, seg: Some(seg), _own: Vec::new() })
        }
    }

    fn px(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }

    fn free(self, conn: &RustConnection) {
        if let Some(seg) = self.seg {
            let _ = conn.shm_detach(seg);
            unsafe { libc::munmap(self.ptr.cast(), self.len * 4) };
        }
    }
}

struct Win {
    role: Role,
    r: Rect,
    /// See-through at the corners, as menus are when the desktop blends windows.
    soft: bool,
    buf: Option<Pixels>,
    cursor: Option<Cursor>,
    opacity: f32,
    /// Catches the pointer where the window itself is not there: for drawing on the screen
    /// of a desktop that does not blend windows.
    glass: Window,
}

/// Conversation with the input method, for typing Chinese and the like.
#[derive(Default)]
struct Ime {
    im: u16,
    ic: u16,
    ready: bool,
    win: Window,
    spot: (i16, i16),
    out: Vec<Input>,
    /// Keys the input method did not want.
    back: Vec<KeyPressEvent>,
}

type XimClient = X11rbClient<Rc<RustConnection>>;

struct Incr {
    to: Window,
    prop: Atom,
    kind: Atom,
    data: Rc<Vec<u8>>,
    at: usize,
}

/// Answers for the clipboard as long as we own it.
struct Clipper {
    win: Window,
    clip: Option<Clip>,
    sending: Vec<Incr>,
}

impl Clipper {
    fn own(&mut self, conn: &RustConnection, a: &Atoms, c: Clip) -> Result<()> {
        conn.set_selection_owner(self.win, a.CLIPBOARD, x11rb::CURRENT_TIME)?;
        conn.flush()?;
        if conn.get_selection_owner(a.CLIPBOARD)?.reply()?.owner != self.win {
            return Err("clipboard is held by another program".into());
        }
        self.clip = Some(c);
        Ok(())
    }

    fn request(&mut self, conn: &RustConnection, a: &Atoms, e: &SelectionRequestEvent) -> Result<()> {
        let prop = if e.property == x11rb::NONE { e.target } else { e.property };
        let (kind, data) = match (&self.clip, e.target) {
            (Some(Clip::Png(_)), t) if t == a.TARGETS => (a.ATOM, None),
            (Some(Clip::Text(_)), t) if t == a.TARGETS => (a.ATOM, None),
            (Some(Clip::File(_)), t) if t == a.TARGETS => (a.ATOM, None),
            (Some(Clip::File(u)), t) if t == a.URIS || t == a.GNOME => (t, Some(linux::file_words(u, t == a.GNOME))),
            (Some(Clip::Png(d)), t) if t == a.PNG => (t, Some(d.clone())),
            (Some(Clip::Text(s)), t) if t == a.UTF8_STRING || t == a.TEXT8 || t == u32::from(AtomEnum::STRING) => (t, Some(s.clone().into_bytes())),
            _ => (0, None),
        };
        let mut granted = prop;
        if kind == a.ATOM {
            let list = match &self.clip {
                Some(Clip::Png(_)) => vec![a.TARGETS, a.PNG],
                Some(Clip::File(_)) => vec![a.TARGETS, a.URIS, a.GNOME],
                _ => vec![a.TARGETS, a.UTF8_STRING, a.TEXT8, AtomEnum::STRING.into()],
            };
            conn.change_property32(PropMode::REPLACE, e.requestor, prop, AtomEnum::ATOM, &list)?;
        } else if let Some(d) = data {
            if d.len() > 200_000 {
                // Large data goes over in pieces.
                conn.change_window_attributes(e.requestor, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE))?;
                conn.change_property32(PropMode::REPLACE, e.requestor, prop, a.INCR, &[d.len() as u32])?;
                self.sending.push(Incr { to: e.requestor, prop, kind, data: Rc::new(d), at: 0 });
            } else {
                conn.change_property8(PropMode::REPLACE, e.requestor, prop, kind, &d)?;
            }
        } else {
            granted = x11rb::NONE;
        }
        let n = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: e.time,
            requestor: e.requestor,
            selection: e.selection,
            target: e.target,
            property: granted,
        };
        conn.send_event(false, e.requestor, EventMask::NO_EVENT, n)?;
        conn.flush()?;
        Ok(())
    }

    /// The reader took one piece: send the next. An empty one ends it.
    fn more(&mut self, conn: &RustConnection, e: &PropertyNotifyEvent) {
        let Some(i) = self.sending.iter().position(|s| s.to == e.window && s.prop == e.atom && e.state == Property::DELETE) else {
            return;
        };
        let s = &mut self.sending[i];
        let end = (s.at + 200_000).min(s.data.len());
        let _ = conn.change_property8(PropMode::REPLACE, s.to, s.prop, s.kind, &s.data[s.at..end]);
        let _ = conn.flush();
        if s.at == end {
            self.sending.remove(i);
        } else {
            s.at = end;
        }
    }
}

pub struct X11 {
    conn: Rc<RustConnection>,
    a: Atoms,
    screen: usize,
    root: Window,
    depth: u8,
    visual: Visualid,
    soft: Option<(Visualid, u32)>,
    soft_gc: u32,
    gc: Gcontext,
    scale: f32,
    hub: Hub,
    wins: HashMap<WinId, Win>,
    /// A panel that has the keyboard, and the window it is from.
    lent: (WinId, Window),
    /// Windows that hold the keyboard, newest last.
    focus: Vec<WinId>,
    grabbed: bool,
    cursors: HashMap<Cursor, xproto::Cursor>,
    keys: GetKeyboardMappingReply,
    min_key: u8,
    bound: Vec<(u32, u8, u16)>,
    clip: Clipper,
    last_click: (Instant, Point, u8, Button),
    xim: Option<XimClient>,
    ime: Ime,
    typing: bool,
    grab_buf: Option<Pixels>,
    pending: Vec<XEvent>,
    tray: Option<super::tray::Tray>,
}

fn connect() -> Result<(Rc<RustConnection>, usize, Atoms)> {
    let (conn, screen) = RustConnection::connect(None).map_err(|e| format!("no X11 display: {e}"))?;
    let a = Atoms::new(&conn)?.reply()?;
    Ok((Rc::new(conn), screen, a))
}

/// Looks at one area of the screen again and again.
pub struct Watch {
    conn: Rc<RustConnection>,
    root: Window,
    size: (i32, i32),
    r: Rect,
    buf: Pixels,
    pointer: bool,
    shape: Option<xfixes::GetCursorImageReply>,
}

pub fn watch(r: Rect, pointer: bool) -> Result<Watch> {
    let (conn, screen, _) = connect()?;
    let s = &conn.setup().roots[screen];
    let (root, size) = (s.root, (s.width_in_pixels as i32, s.height_in_pixels as i32));
    let pointer = pointer && xfixes::query_version(&conn, 4, 0).is_ok_and(|c| c.reply().is_ok());
    let buf = Pixels::new(&conn, r.area() as usize);
    Ok(Watch { conn, root, size, r, buf, pointer, shape: None })
}

impl super::linux::film::Camera for Watch {
    fn shoot(&mut self, into: &mut Vec<u32>) -> Result<()> {
        let (c, len) = (&self.conn, self.r.area() as usize);
        let (x, y, w, h) = (self.r.x as i16, self.r.y as i16, self.r.w as u16, self.r.h as u16);
        // Both asked at once, so that the pointer is where the picture shows it.
        let look = if self.pointer { Some(xfixes::get_cursor_image(c)?) } else { None };
        into.clear();
        if let Some(seg) = self.buf.seg {
            c.shm_get_image(self.root, x, y, w, h, !0, ImageFormat::Z_PIXMAP.into(), seg, 0)?.reply()?;
            into.extend_from_slice(&self.buf.px()[..len]);
        } else {
            let d = c.get_image(ImageFormat::Z_PIXMAP, self.root, x, y, w, h, !0)?.reply()?.data;
            into.extend(d.as_chunks::<4>().0.iter().map(|c| u32::from_ne_bytes(*c)));
        }
        if let Some(l) = look.and_then(|l| l.reply().ok()) {
            self.shape = Some(l);
        }
        if let Some(s) = &self.shape {
            let img = Image { w: s.width as i32, h: s.height as i32, px: s.cursor_image.clone() };
            let at = pt(s.x as i32 - s.xhot as i32, s.y as i32 - s.yhot as i32);
            Canvas::new(into, self.r.w as usize, self.r).blend(&img, at, 255);
        }
        Ok(())
    }

    fn follow(&mut self, x: i32, y: i32) {
        (self.r.x, self.r.y) = (x.clamp(0, (self.size.0 - self.r.w).max(0)), y.clamp(0, (self.size.1 - self.r.h).max(0)));
    }
}

/// Mouse and keyboard, asked again and again.
pub struct Looker {
    conn: Rc<RustConnection>,
    root: Window,
    first: u8,
    wide: usize,
    syms: Vec<u32>,
}

pub fn hands() -> Result<Looker> {
    let (conn, screen, _) = connect()?;
    let setup = conn.setup();
    let (root, first, last) = (setup.roots[screen].root, setup.min_keycode, setup.max_keycode);
    let map = conn.get_keyboard_mapping(first, last - first + 1)?.reply()?;
    Ok(Looker { conn, root, first, wide: map.keysyms_per_keycode as usize, syms: map.keysyms })
}

impl super::Hands for Looker {
    fn look(&mut self) -> super::Held {
        let (p, k) = (self.conn.query_pointer(self.root), self.conn.query_keymap());
        let mut h = super::Held::default();
        if let Some(p) = p.ok().and_then(|c| c.reply().ok()) {
            let on = |m: KeyButMask| u16::from(p.mask) & u16::from(m) != 0;
            h.at = Some(pt(p.root_x as i32, p.root_y as i32));
            (h.main, h.other) = (on(KeyButMask::BUTTON1), on(KeyButMask::BUTTON2) || on(KeyButMask::BUTTON3));
            h.mods = X11::mods(p.mask);
            h.meta = on(KeyButMask::MOD4);
        }
        let down = k.ok().and_then(|c| c.reply().ok()).map_or([0; 32], |r| r.keys);
        for code in (self.first..=255).filter(|c| down[*c as usize / 8] >> (c % 8) & 1 == 1) {
            let n = (code - self.first) as usize * self.wide;
            let Some(all) = self.syms.get(n..n + self.wide) else { continue };
            let key = linux::key_from_syms(all[0], all.iter().copied().find(|s| (0x21..0x7F).contains(s)));
            if !matches!(key, Key::Shift | Key::Alt | Key::Other) {
                h.keys.push(key);
            }
        }
        h
    }
}

pub fn run(mut app: App, ask: Ask, listen: bool) -> Result<()> {
    let mut x = X11::new(Hub::new(listen))?;
    app.start(&mut x);
    if ask != Ask::default() {
        app.ask(&mut x, ask);
        app.flush(&mut x);
    }
    while !x.hub.quit {
        x.conn.flush()?;
        x.read_events()?;
        while let Some(e) = x.next(&app) {
            app.on(&mut x, e);
        }
        app.flush(&mut x);
        x.conn.flush()?;
        if x.hub.quit {
            break;
        }
        // Waiting for a reply may have pulled in events already: look before sleeping.
        x.read_events()?;
        if x.pending.is_empty() && x.hub.queue.is_empty() {
            let fds = [x.conn.stream().as_raw_fd(), x.tray.as_ref().map_or(-1, |t| t.fd())];
            if x.hub.wait(&fds)[1]
                && let Some(t) = &mut x.tray
            {
                t.read(&mut x.hub.queue);
            }
        }
    }
    // X11 asks the owner for the contents at every paste, so somebody has to stay.
    if let Some(c) = &x.clip.clip {
        linux::leave_clipboard(c);
    }
    Ok(())
}

/// Hold the clipboard until somebody else copies something.
pub fn serve(clip: Clip, ready: impl FnOnce()) {
    let go = || -> Result<()> {
        let (conn, screen, a) = connect()?;
        let root = conn.setup().roots[screen].root;
        let mut c = Clipper { win: helper_window(&conn, root)?, clip: None, sending: Vec::new() };
        c.own(&conn, &a, clip)?;
        ready();
        loop {
            match conn.wait_for_event()? {
                XEvent::SelectionRequest(e) => c.request(&conn, &a, &e)?,
                XEvent::PropertyNotify(e) => c.more(&conn, &e),
                XEvent::SelectionClear(_) if c.sending.is_empty() => return Ok(()),
                XEvent::SelectionClear(_) => c.clip = None,
                _ => {}
            }
            if c.clip.is_none() && c.sending.is_empty() {
                return Ok(());
            }
        }
    };
    let _ = go();
}

fn helper_window(conn: &RustConnection, root: Window) -> Result<Window> {
    let w = conn.generate_id()?;
    conn.create_window(0, w, root, -10, -10, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new())?;
    conn.change_window_attributes(w, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE))?;
    Ok(w)
}

impl X11 {
    /// For a few windows of somebody who otherwise does without X.
    pub fn beside() -> Result<X11> {
        X11::new(Hub::quiet())
    }

    pub fn fd(&self) -> RawFd {
        self.conn.stream().as_raw_fd()
    }

    pub fn flush(&self) {
        let _ = self.conn.flush();
    }

    fn new(hub: Hub) -> Result<X11> {
        let (conn, screen, a) = connect()?;
        let s = &conn.setup().roots[screen];
        let (root, depth, visual) = (s.root, s.root_depth, s.root_visual);
        if !matches!(depth, 24 | 32) {
            return Err(format!("unsupported screen depth {depth}").into());
        }
        conn.extension_information(shm::X11_EXTENSION_NAME)?;
        conn.extension_information(shape::X11_EXTENSION_NAME)?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, root, &CreateGCAux::new().graphics_exposures(0))?;
        let (lo, hi) = (conn.setup().min_keycode, conn.setup().max_keycode);
        let keys = conn.get_keyboard_mapping(lo, hi - lo + 1)?.reply()?;
        let win = helper_window(&conn, root)?;
        let scale = ui_scale(&conn);
        Ok(X11 {
            a,
            screen,
            root,
            depth,
            visual,
            soft: None,
            soft_gc: 0,
            gc,
            scale,
            hub,
            wins: HashMap::new(),
            lent: (0, 0),
            focus: Vec::new(),
            grabbed: false,
            cursors: HashMap::new(),
            keys,
            min_key: lo,
            bound: Vec::new(),
            clip: Clipper { win, clip: None, sending: Vec::new() },
            last_click: (Instant::now() - Duration::from_secs(9), pt(-99, -99), 0, Button::Left),
            xim: None,
            ime: Ime::default(),
            typing: false,
            grab_buf: None,
            pending: Vec::new(),
            tray: None,
            conn,
        })
    }

    pub fn monitors(&self) -> Vec<Rect> {
        let m = self.conn.randr_get_monitors(self.root, true).ok().and_then(|c| c.reply().ok());
        let mut v: Vec<Rect> =
            m.map(|m| m.monitors.iter().map(|m| rect(m.x as i32, m.y as i32, m.width as i32, m.height as i32)).collect()).unwrap_or_default();
        // Mirrored outputs report the same area twice.
        let all = v.clone();
        let mut i = 0;
        v.retain(|r| {
            i += 1;
            !all[..i - 1].iter().any(|o| o.contains_rect(r))
        });
        if v.is_empty() {
            let s = &self.conn.setup().roots[self.screen];
            v.push(rect(0, 0, s.width_in_pixels as i32, s.height_in_pixels as i32));
        }
        v
    }

    fn read_screen(&mut self, r: Rect) -> Result<Image> {
        let len = r.area() as usize;
        if self.grab_buf.as_ref().is_none_or(|b| b.len < len) {
            if let Some(b) = self.grab_buf.take() {
                b.free(&self.conn);
            }
            self.grab_buf = Some(Pixels::new(&self.conn, len));
        }
        let (x, y, w, h) = (r.x as i16, r.y as i16, r.w as u16, r.h as u16);
        let buf = self.grab_buf.as_mut().unwrap();
        let px: Vec<u32> = if let Some(seg) = buf.seg {
            self.conn.shm_get_image(self.root, x, y, w, h, !0, ImageFormat::Z_PIXMAP.into(), seg, 0)?.reply()?;
            buf.px()[..len].iter().map(|p| p | 0xFF00_0000).collect()
        } else {
            let d = self.conn.get_image(ImageFormat::Z_PIXMAP, self.root, x, y, w, h, !0)?.reply()?.data;
            d.as_chunks::<4>().0.iter().map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]]) | 0xFF00_0000).collect()
        };
        if px.len() != len {
            return Err("the screen sent too few pixels".into());
        }
        Ok(Image { w: r.w, h: r.h, px })
    }

    /// The window of ours that an event on this one is for.
    fn owner(&self, w: Window) -> Window {
        self.wins.iter().find(|o| o.1.glass == w).map_or(w, |o| *o.0)
    }

    /// Visible windows, topmost first, without invisible shadow borders.
    fn windows(&self, only: Option<Window>) -> Vec<WinInfo> {
        let c = &self.conn;
        let list = |w: Window, p: Atom| -> Vec<u32> {
            c.get_property(false, w, p, AtomEnum::ANY, 0, 4096)
                .ok()
                .and_then(|r| r.reply().ok())
                .and_then(|r| r.value32().map(|v| v.collect()))
                .unwrap_or_default()
        };
        let mut ids: Vec<(Window, bool)> = list(self.root, self.a._NET_CLIENT_LIST_STACKING).into_iter().map(|w| (w, true)).collect();
        // Menus and tool tips are not in the list; they sit on top.
        let managed: Vec<Window> = ids.iter().map(|i| i.0).collect();
        if let Some(t) = c.query_tree(self.root).ok().and_then(|r| r.reply().ok()) {
            ids.extend(t.children.iter().filter(|w| !managed.contains(w)).map(|w| (*w, false)));
        }
        if let Some(w) = only {
            ids = vec![(w, true)];
        }
        let asked: Vec<_> = ids
            .iter()
            .rev()
            .filter(|(w, _)| !self.wins.contains_key(w))
            .map(|&(w, m)| {
                (
                    w,
                    m,
                    c.get_window_attributes(w),
                    c.get_geometry(w),
                    c.translate_coordinates(w, self.root, 0, 0),
                    c.get_property(false, w, self.a._NET_FRAME_EXTENTS, AtomEnum::CARDINAL, 0, 4),
                    c.get_property(false, w, self.a._GTK_FRAME_EXTENTS, AtomEnum::CARDINAL, 0, 4),
                    c.get_property(false, w, self.a._NET_WM_NAME, self.a.UTF8_STRING, 0, 64),
                    c.get_property(false, w, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 64),
                    c.get_property(false, w, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 64),
                )
            })
            .collect();
        let mut out = Vec::new();
        for (id, managed, attr, geo, at, frame, gtk, name, class, old_name) in asked {
            let (Ok(attr), Ok(geo), Ok(at)) = (attr, geo, at) else { continue };
            let (Ok(attr), Ok(geo), Ok(at)) = (attr.reply(), geo.reply(), at.reply()) else { continue };
            if attr.map_state != MapState::VIEWABLE || attr.class == WindowClass::INPUT_ONLY || (!managed && !attr.override_redirect) {
                continue;
            }
            let four = |r: Option<GetPropertyReply>| -> [i32; 4] {
                let v: Vec<u32> = r.and_then(|r| r.value32().map(|v| v.collect())).unwrap_or_default();
                if v.len() == 4 { [v[0] as i32, v[1] as i32, v[2] as i32, v[3] as i32] } else { [0; 4] }
            };
            let (f, g) = (four(frame.ok().and_then(|c| c.reply().ok())), four(gtk.ok().and_then(|c| c.reply().ok())));
            let (x, y, w, h) = (at.dst_x as i32, at.dst_y as i32, geo.width as i32, geo.height as i32);
            let r = Rect::from_edges(x - f[0] + g[0], y - f[2] + g[2], x + w + f[1] - g[1], y + h + f[3] - g[3]);
            if r.w < 24 || r.h < 16 {
                continue;
            }
            let words = |r: Option<GetPropertyReply>| r.map(|n| String::from_utf8_lossy(&n.value).into_owned()).unwrap_or_default();
            let (new, old) = (words(name.ok().and_then(|n| n.reply().ok())), words(old_name.ok().and_then(|n| n.reply().ok())));
            let title = if new.is_empty() { old } else { new };
            // Two names, each with a zero at its end; the second is the program's.
            let class = class.ok().and_then(|n| n.reply().ok()).map(|n| String::from_utf8_lossy(&n.value).into_owned()).unwrap_or_default();
            let app = linux::app_name(class.split('\0').nth(1).unwrap_or_default());
            out.push(WinInfo { id: id as u64, rect: r, title, app });
        }
        out
    }

    /// Windows that hold the icons of the desktop, where the picture behind them stays
    /// when they turn clear: it is the root window's own, or they never had one.
    fn icons(&self) -> Vec<Window> {
        let c = &self.conn;
        let value = |w: Window, p: Atom| c.get_property(false, w, p, AtomEnum::ANY, 0, 64).ok()?.reply().ok();
        let first = |w: Window, p: Atom| value(w, p).and_then(|r| r.value32()?.next());
        let root = first(self.root, self.a._XROOTPMAP_ID).is_some();
        let all: Vec<Window> = value(self.root, self.a._NET_CLIENT_LIST_STACKING).and_then(|r| Some(r.value32()?.collect())).unwrap_or_default();
        let clear = |w: Window| c.get_geometry(w).ok().and_then(|g| g.reply().ok()).is_some_and(|g| g.depth == 32);
        all.into_iter().filter(|w| first(*w, self.a._NET_WM_WINDOW_TYPE) == Some(self.a._NET_WM_WINDOW_TYPE_DESKTOP) && (root || clear(*w))).collect()
    }

    /// Pictures with transparency can be shown only while something blends the windows.
    fn soft(&mut self) -> Option<(Visualid, u32)> {
        let name = format!("_NET_WM_CM_S{}", self.screen);
        let atom = self.conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom;
        if self.conn.get_selection_owner(atom).ok()?.reply().ok()?.owner == x11rb::NONE {
            return None;
        }
        if self.soft.is_none() {
            let screen = &self.conn.setup().roots[self.screen];
            let deep = screen.allowed_depths.iter().find(|d| d.depth == 32)?;
            let v = deep.visuals.iter().find(|v| v.class == VisualClass::TRUE_COLOR && v.red_mask == 0xFF0000)?.visual_id;
            let map = self.conn.generate_id().ok()?;
            self.conn.create_colormap(ColormapAlloc::NONE, map, self.root, v).ok()?;
            self.soft = Some((v, map));
        }
        self.soft
    }

    fn put(&self, id: WinId, areas: &[Rect]) {
        let Some(w) = self.wins.get(&id) else { return };
        let Some(buf) = &w.buf else { return };
        let (depth, gc) = if w.soft { (32, self.soft_gc) } else { (self.depth, self.gc) };
        for a in areas {
            let a = a.intersect(&w.r);
            if a.is_empty() {
                continue;
            }
            let (x, y) = (a.x - w.r.x, a.y - w.r.y);
            if let Some(seg) = buf.seg {
                let _ = self.conn.shm_put_image(
                    id,
                    gc,
                    w.r.w as u16,
                    w.r.h as u16,
                    x as u16,
                    y as u16,
                    a.w as u16,
                    a.h as u16,
                    x as i16,
                    y as i16,
                    depth,
                    ImageFormat::Z_PIXMAP.into(),
                    false,
                    seg,
                    0,
                );
            } else {
                // Without shared memory: rows in packets the server accepts.
                let max = (self.conn.maximum_request_bytes() - 64) / (a.w as usize * 4);
                let px = unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) };
                let mut row = 0;
                while row < a.h {
                    let n = (a.h - row).min(max.max(1) as i32);
                    let mut d = Vec::with_capacity((a.w * n * 4) as usize);
                    for yy in y + row..y + row + n {
                        let i = (yy * w.r.w + x) as usize;
                        d.extend(px[i..i + a.w as usize].iter().flat_map(|p| p.to_ne_bytes()));
                    }
                    let _ = self.conn.put_image(ImageFormat::Z_PIXMAP, id, gc, a.w as u16, n as u16, x as i16, (y + row) as i16, 0, depth, &d);
                    row += n;
                }
            }
        }
    }

    // ---- keyboard -------------------------------------------------------------------

    fn sym(&self, code: u8, col: usize) -> u32 {
        let n = self.keys.keysyms_per_keycode as usize;
        let i = (code.saturating_sub(self.min_key)) as usize * n + col;
        if col < n { self.keys.keysyms.get(i).copied().unwrap_or(0) } else { 0 }
    }

    fn key_of(&self, code: u8) -> Key {
        // The Latin letter on the key, also under a Russian or Greek layout.
        let n = self.keys.keysyms_per_keycode as usize;
        let latin = (0..n).map(|c| self.sym(code, c)).find(|s| (0x21..0x7F).contains(s));
        linux::key_from_syms(self.sym(code, 0), latin)
    }

    fn text_of(&self, code: u8, state: u16) -> Option<char> {
        let on = |m: KeyButMask| state & u16::from(m) != 0;
        let shift = on(KeyButMask::SHIFT) as usize;
        let group = ((state >> 13) & 1) as usize;
        let mut col = group * 2 + shift;
        if on(KeyButMask::MOD5) {
            col += 4;
        }
        let mut s = self.sym(code, col);
        if s == 0 {
            s = self.sym(code, col & !1);
        }
        // Number pad: digits are on the shifted level when Num Lock is on.
        if (0xFF95..=0xFF9F).contains(&s) && on(KeyButMask::MOD2) {
            s = self.sym(code, 1);
        }
        let c = match s {
            0x20..=0x7E | 0xA0..=0xFF => char::from_u32(s),
            0x0100_0000..=0x0110_FFFF => char::from_u32(s - 0x0100_0000),
            0xFFAA..=0xFFB9 | 0xFFBD => char::from_u32(s - 0xFF80),
            _ => None,
        }?;
        Some(if on(KeyButMask::LOCK) { if shift == 1 { c.to_lowercase().next()? } else { c.to_uppercase().next()? } } else { c })
    }

    fn mods(state: impl Into<u16>) -> Mods {
        let state: u16 = state.into();
        let on = |m: KeyButMask| state & u16::from(m) != 0;
        Mods { ctrl: on(KeyButMask::CONTROL), shift: on(KeyButMask::SHIFT), alt: on(KeyButMask::MOD1) }
    }

    fn code_for(&self, k: Key) -> Option<u8> {
        let hi = self.conn.setup().max_keycode;
        let codes = self.min_key..=hi;
        // A digit should mean the digit row, not the number pad.
        codes.clone().find(|&c| self.key_of(c) == k)
    }

    fn key_press(&mut self, e: &KeyPressEvent) {
        let Some(&id) = self.focus.last() else {
            // A pin that was clicked: the keyboard follows the system focus.
            let k = Input::Key(self.key_of(e.detail), Self::mods(e.state));
            return self.hub.queue.push_back(Event::Input(e.event, k));
        };
        let (k, m) = (self.key_of(e.detail), Self::mods(e.state));
        if u16::from(e.state) & u16::from(KeyButMask::MOD4) != 0 {
            return self.hub.queue.push_back(Event::MetaKey(id, k, m));
        }
        self.hub.queue.push_back(Event::Input(id, Input::Key(k, m)));
        if !m.ctrl
            && !m.alt
            && self.typing
            && let Some(c) = self.text_of(e.detail, e.state.into())
        {
            self.hub.queue.push_back(Event::Input(id, Input::Text(c.into())));
        }
    }

    // ---- events ------------------------------------------------------------------------

    pub fn read_events(&mut self) -> Result<()> {
        while let Some(e) = self.conn.poll_for_event()? {
            self.pending.push(e);
        }
        Ok(())
    }

    pub fn next(&mut self, app: &App) -> Option<Event> {
        loop {
            if let Some(e) = self.hub.queue.pop_front() {
                if matches!(e, Event::Timer(T_GRAB)) {
                    let holder = self.focus.last().copied().filter(|i| matches!(self.wins[i].role, Role::Overlay | Role::Menu));
                    if let Some(id) = holder.filter(|_| !self.grabbed) {
                        self.grab_input(id);
                    }
                    continue;
                }
                return Some(e);
            }
            if self.pending.is_empty() {
                let _ = self.read_events();
                if self.pending.is_empty() {
                    return None;
                }
            }
            let e = self.pending.remove(0);
            // Only the newest pointer position matters, except while drawing.
            if matches!(e, XEvent::MotionNotify(_)) && matches!(self.pending.first(), Some(XEvent::MotionNotify(_))) && !app.wants_every_move() {
                continue;
            }
            self.translate(e);
        }
    }

    fn translate(&mut self, e: XEvent) {
        if let Some(x) = &mut self.xim {
            match x.filter_event(&e, &mut self.ime) {
                Ok(true) => return self.ime_results(),
                Ok(false) => {}
                Err(_) => {
                    self.xim = None;
                    self.ime = Ime::default();
                }
            }
        }
        match e {
            XEvent::KeyPress(e) => {
                let code = e.detail;
                let plain = u16::from(e.state) & 0x4D;
                if let Some(b) = self.bound.iter().find(|b| b.1 == code && b.2 == plain && e.event == self.root) {
                    return self.hub.queue.push_back(Event::Hotkey(b.0));
                }
                if self.typing && self.ime.ready {
                    let (im, ic) = (self.ime.im, self.ime.ic);
                    if let Some(x) = &mut self.xim
                        && x.forward_event(im, ic, xim::ForwardEventFlag::empty(), &e).is_ok()
                    {
                        return;
                    }
                }
                self.key_press(&e);
            }
            XEvent::KeyRelease(e) if !self.typing && matches!(self.key_of(e.detail), Key::Space | Key::Alt) => {
                // A key held down repeats as a release and a press at the same moment.
                let _ = self.read_events();
                let again = matches!(self.pending.first(), Some(XEvent::KeyPress(p)) if p.detail == e.detail && p.time == e.time);
                if let Some(&id) = self.focus.last()
                    && !again
                {
                    self.hub.queue.push_back(Event::Input(id, Input::Lift(self.key_of(e.detail))));
                }
            }
            XEvent::KeyRelease(e) if self.typing && self.ime.ready => {
                let (im, ic) = (self.ime.im, self.ime.ic);
                if let Some(x) = &mut self.xim {
                    let _ = x.forward_event(im, ic, xim::ForwardEventFlag::empty(), &e);
                }
            }
            XEvent::MotionNotify(e) => {
                let p = pt(e.root_x as i32, e.root_y as i32);
                self.hub.queue.push_back(Event::Input(self.owner(e.event), Input::Move(p, Self::mods(e.state))));
            }
            XEvent::ButtonPress(e) => {
                let win = self.owner(e.event);
                let at = pt(e.root_x as i32, e.root_y as i32);
                let mods = Self::mods(e.state);
                let button = match e.detail {
                    1 => Button::Left,
                    2 => Button::Middle,
                    3 => Button::Right,
                    4..=7 => {
                        let steps = if e.detail % 2 == 0 { 1.0 } else { -1.0 };
                        // Sideways wheels do what the wheel does with Shift.
                        let mods = Mods { shift: mods.shift || e.detail > 5, ..mods };
                        return self.hub.queue.push_back(Event::Input(win, Input::Wheel { at, steps, mods }));
                    }
                    _ => return,
                };
                let (t, p, n, b) = self.last_click;
                let near = (p.x - at.x).abs() <= 4 && (p.y - at.y).abs() <= 4;
                let clicks = if b == button && near && t.elapsed() < Duration::from_millis(400) { n + 1 } else { 1 };
                self.last_click = (Instant::now(), at, clicks, button);
                if self.wins.get(&e.event).is_some_and(|w| w.role == Role::Pin) {
                    let _ = self.conn.set_input_focus(InputFocus::PARENT, e.event, e.time);
                }
                self.hub.queue.push_back(Event::Input(win, Input::Down { at, button, clicks, mods }));
            }
            XEvent::ButtonRelease(e) => {
                let button = match e.detail {
                    1 => Button::Left,
                    2 => Button::Middle,
                    3 => Button::Right,
                    _ => return,
                };
                let at = pt(e.root_x as i32, e.root_y as i32);
                self.hub.queue.push_back(Event::Input(self.owner(e.event), Input::Up { at, button, mods: Self::mods(e.state) }));
            }
            XEvent::Expose(e) => {
                if let Some(w) = self.wins.get(&e.window) {
                    let r = rect(w.r.x + e.x as i32, w.r.y + e.y as i32, e.width as i32, e.height as i32);
                    self.put(e.window, &[r]);
                }
            }
            XEvent::VisibilityNotify(e) if e.state != Visibility::UNOBSCURED => self.raise_pin(e.window),
            // For the large windows this word means that they are to be closed.
            XEvent::LeaveNotify(e) if e.mode == NotifyMode::NORMAL => {
                if self.wins.get(&e.event).is_some_and(|w| w.role != Role::Window) {
                    self.hub.queue.push_back(Event::Leave(e.event));
                }
            }
            XEvent::ClientMessage(e) if e.type_ == self.a.WM_PROTOCOLS && e.data.as_data32()[0] == self.a.WM_DELETE_WINDOW => {
                self.hub.queue.push_back(Event::Leave(e.window));
            }
            XEvent::ConfigureNotify(e) => {
                // The window manager may have moved it elsewhere.
                if let Some(w) = self.wins.get_mut(&e.window)
                    && !w.role.is_popup()
                    && e.response_type & 0x80 != 0
                {
                    (w.r.x, w.r.y) = (e.x as i32, e.y as i32);
                }
            }
            XEvent::SelectionRequest(e) => {
                let _ = self.clip.request(&self.conn, &self.a, &e);
            }
            XEvent::SelectionClear(_) => self.clip.clip = None,
            XEvent::PropertyNotify(e) => self.clip.more(&self.conn, &e),
            XEvent::MappingNotify(_) => {
                let (lo, hi) = (self.conn.setup().min_keycode, self.conn.setup().max_keycode);
                if let Some(k) = self.conn.get_keyboard_mapping(lo, hi - lo + 1).ok().and_then(|c| c.reply().ok()) {
                    self.keys = k;
                }
            }
            _ => {}
        }
    }

    /// Pins stay on top: when a foreign window covers one, lift it again.
    fn raise_pin(&mut self, id: Window) {
        let Some(w) = self.wins.get(&id) else { return };
        let Some(t) = self.conn.query_tree(self.root).ok().and_then(|r| r.reply().ok()) else { return };
        let above = t.children.iter().skip_while(|c| **c != id).skip(1).filter(|c| !self.wins.contains_key(c));
        let covered = above.copied().any(|o| {
            let a = self.conn.get_window_attributes(o).ok().and_then(|r| r.reply().ok());
            let g = self.conn.get_geometry(o).ok().and_then(|r| r.reply().ok());
            a.is_some_and(|a| a.map_state == MapState::VIEWABLE && a.class != WindowClass::INPUT_ONLY && !a.override_redirect)
                && g.is_some_and(|g| rect(g.x as i32, g.y as i32, g.width as i32, g.height as i32).intersects(&w.r))
        });
        if covered {
            let _ = self.conn.configure_window(id, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        }
    }

    // ---- input method --------------------------------------------------------------------

    fn ime_results(&mut self) {
        let Some(&id) = self.focus.last() else { return };
        for i in std::mem::take(&mut self.ime.out) {
            self.hub.queue.push_back(Event::Input(id, i));
        }
        for k in std::mem::take(&mut self.ime.back) {
            if k.response_type & 0x7F == KEY_PRESS_EVENT {
                self.key_press(&k);
            }
        }
    }

    /// Take keyboard and pointer, trying again while a menu still holds them.
    fn grab_input(&mut self, id: WinId) {
        let mask = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
        self.grabbed = false;
        for _ in 0..10 {
            let k = self.conn.grab_keyboard(true, id, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC);
            let k = k.ok().and_then(|c| c.reply().ok()).is_some_and(|r| r.status == GrabStatus::SUCCESS);
            let p = self.conn.grab_pointer(true, id, mask, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, x11rb::CURRENT_TIME);
            let p = p.ok().and_then(|c| c.reply().ok()).is_some_and(|r| r.status == GrabStatus::SUCCESS);
            if k && p {
                self.grabbed = true;
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // An open menu somewhere still holds them: ask again in a moment.
        self.hub.after(80, T_GRAB);
    }

    fn convert(&mut self, target: Atom) -> Option<Vec<u8>> {
        let (c, win, prop) = (self.conn.clone(), self.clip.win, self.a.JIE_CLIP);
        c.delete_property(win, prop).ok()?;
        c.convert_selection(win, self.a.CLIPBOARD, target, prop, x11rb::CURRENT_TIME).ok()?;
        c.flush().ok()?;
        let end = Instant::now() + Duration::from_secs(3);
        let wait = |me: &mut X11, want: &dyn Fn(&XEvent) -> bool| -> Option<XEvent> {
            while Instant::now() < end {
                match c.poll_for_event().ok()? {
                    Some(e) if want(&e) => return Some(e),
                    Some(e) => me.pending.push(e),
                    None => std::thread::sleep(Duration::from_millis(2)),
                }
            }
            None
        };
        let e = wait(self, &|e| matches!(e, XEvent::SelectionNotify(n) if n.requestor == win))?;
        let XEvent::SelectionNotify(n) = e else { return None };
        if n.property == x11rb::NONE {
            return None;
        }
        let read = |c: &RustConnection| c.get_property(true, win, prop, AtomEnum::ANY, 0, u32::MAX / 4).ok()?.reply().ok();
        let r = read(&self.conn)?;
        if r.type_ != self.a.INCR {
            return Some(r.value);
        }
        let mut all = Vec::new();
        loop {
            wait(self, &|e| matches!(e, XEvent::PropertyNotify(n) if n.window == win && n.atom == prop && n.state == Property::NEW_VALUE))?;
            let part = read(&self.conn)?;
            if part.value.is_empty() {
                return Some(all);
            }
            all.extend(part.value);
        }
    }
}

impl X11 {
    /// Carry a file with the pointer until it is let go over another program, in the way
    /// all X programs share ("XDND").
    fn carry(&mut self, id: WinId, f: &Path, small: &Image) -> Result<bool> {
        let (c, a) = (self.conn.clone(), self.a);
        let uri = format!("file://{}\r\n", linux::escape(&f.display().to_string()));
        c.set_selection_owner(id, a.XdndSelection, x11rb::CURRENT_TIME)?;
        // The picture beside the pointer, never under it: what is there gets the file.
        let k = (96.0 * self.scale / small.w.max(small.h) as f32).min(1.0);
        let img = small.resized(((small.w as f32 * k) as i32).max(1), ((small.h as f32 * k) as i32).max(1));
        let at = self.pointer() + pt(14, 14);
        let icon = self.open(Role::Mark, rect(at.x, at.y, img.w, img.h))?;
        let r = rect(at.x, at.y, img.w, img.h);
        self.paint(icon, &[r], &mut |c| {
            c.clear(r, 0xFFFFFFFF);
            c.blend(&img, pt(r.x, r.y), 255);
            c.frame(r, 1, 0xFF808080);
        });
        let hand = load_cursor(&c, self.screen, Cursor::Move).unwrap_or(x11rb::NONE);
        let mask = EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
        let got = c.grab_pointer(false, id, mask, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, hand, x11rb::CURRENT_TIME)?.reply()?;
        let taken = if got.status == GrabStatus::SUCCESS { self.carry_on(id, icon, &uri) } else { Ok(false) };
        self.close(icon);
        taken
    }

    fn carry_on(&mut self, id: WinId, icon: WinId, uri: &str) -> Result<bool> {
        let (c, a) = (self.conn.clone(), self.a);
        let tell = |to: Window, kind: Atom, data: [u32; 5]| -> Result<()> {
            c.send_event(false, to, EventMask::NO_EVENT, ClientMessageEvent::new(32, to, kind, data))?;
            Ok(())
        };
        let root = self.root;
        // The window below the pointer that says it takes things, and its version.
        let below = |own: &HashMap<WinId, Win>| -> Option<(Window, u32)> {
            let mut w = root;
            loop {
                let child = c.query_pointer(w).ok()?.reply().ok()?.child;
                if child == x11rb::NONE || own.contains_key(&child) {
                    return None;
                }
                let p = c.get_property(false, child, a.XdndAware, AtomEnum::ATOM, 0, 1).ok()?.reply().ok()?;
                if let Some(v) = p.value32().and_then(|mut v| v.next()) {
                    return Some((child, v.min(5)));
                }
                w = child;
            }
        };
        let (mut over, mut willing) = (None::<(Window, u32)>, false);
        let mut dropped = None;
        loop {
            let e = match (dropped, c.poll_for_event()?) {
                (_, Some(e)) => e,
                (None, None) => c.wait_for_event()?,
                (Some(since), None) => {
                    if Instant::now().duration_since(since) > Duration::from_secs(4) {
                        // Some never say that they are done, but have read the file by now.
                        return Ok(true);
                    }
                    std::thread::sleep(Duration::from_millis(4));
                    continue;
                }
            };
            match e {
                XEvent::MotionNotify(e) if dropped.is_none() => {
                    let p = pt(e.root_x as i32, e.root_y as i32);
                    if let Some(w) = self.wins.get(&icon) {
                        let r = w.r;
                        self.place(icon, rect(p.x + 14, p.y + 14, r.w, r.h));
                    }
                    let now = below(&self.wins);
                    if now != over {
                        if let Some((w, _)) = over {
                            tell(w, a.XdndLeave, [id, 0, 0, 0, 0])?;
                        }
                        if let Some((w, v)) = now {
                            tell(w, a.XdndEnter, [id, v << 24, a.URIS, 0, 0])?;
                        }
                        (over, willing) = (now, false);
                    }
                    if let Some((w, _)) = over {
                        let xy = (p.x as u32) << 16 | (p.y as u32 & 0xFFFF);
                        tell(w, a.XdndPosition, [id, 0, xy, e.time, a.XdndActionCopy])?;
                    }
                    c.flush()?;
                }
                XEvent::ClientMessage(e) if e.type_ == a.XdndStatus => willing = e.data.as_data32()[1] & 1 == 1,
                XEvent::ClientMessage(e) if e.type_ == a.XdndFinished => return Ok(true),
                XEvent::ButtonRelease(e) if dropped.is_none() => {
                    c.ungrab_pointer(x11rb::CURRENT_TIME)?;
                    self.place(icon, rect(-20000, 0, 1, 1));
                    let Some((w, _)) = over else { return Ok(false) };
                    // The last answer may still be on its way.
                    let end = Instant::now() + Duration::from_millis(300);
                    while !willing && Instant::now() < end {
                        match c.poll_for_event()? {
                            Some(XEvent::ClientMessage(e)) if e.type_ == a.XdndStatus => willing = e.data.as_data32()[1] & 1 == 1,
                            Some(XEvent::SelectionRequest(e)) => self.give(&e, uri)?,
                            Some(e) => self.pending.push(e),
                            None => std::thread::sleep(Duration::from_millis(4)),
                        }
                    }
                    if !willing {
                        tell(w, a.XdndLeave, [id, 0, 0, 0, 0])?;
                        return Ok(false);
                    }
                    tell(w, a.XdndDrop, [id, 0, e.time, 0, 0])?;
                    c.flush()?;
                    dropped = Some(Instant::now());
                }
                XEvent::SelectionRequest(e) if e.selection == a.XdndSelection => self.give(&e, uri)?,
                // What the picture passed over has to be drawn again.
                e @ XEvent::Expose(_) => self.translate(e),
                e => self.pending.push(e),
            }
        }
    }

    /// The address of the file, for whoever asks while it is carried.
    fn give(&mut self, e: &SelectionRequestEvent, uri: &str) -> Result<()> {
        let (c, a) = (&self.conn, &self.a);
        let prop = if e.property == x11rb::NONE { e.target } else { e.property };
        let mut granted = prop;
        if e.target == a.URIS {
            c.change_property8(PropMode::REPLACE, e.requestor, prop, a.URIS, uri.as_bytes())?;
        } else if e.target == a.TARGETS {
            c.change_property32(PropMode::REPLACE, e.requestor, prop, AtomEnum::ATOM, &[a.TARGETS, a.URIS])?;
        } else {
            granted = x11rb::NONE;
        }
        let n = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: e.time,
            requestor: e.requestor,
            selection: e.selection,
            target: e.target,
            property: granted,
        };
        c.send_event(false, e.requestor, EventMask::NO_EVENT, n)?;
        c.flush()?;
        Ok(())
    }
}

impl Role {
    /// Placed by us alone, without the window manager.
    fn is_popup(self) -> bool {
        self != Role::Window
    }
}

fn ui_scale(conn: &RustConnection) -> f32 {
    if let Some(s) = std::env::var("JIE_SCALE").ok().and_then(|s| s.parse::<f32>().ok()) {
        return s.clamp(0.5, 4.0);
    }
    let db = x11rb::resource_manager::new_from_default(conn).ok();
    let dpi = db.and_then(|d| d.get_value::<f32>("Xft.dpi", "").ok().flatten()).unwrap_or(96.0);
    let gdk = std::env::var("GDK_SCALE").ok().and_then(|s| s.parse::<f32>().ok()).unwrap_or(1.0);
    (dpi / 96.0).max(gdk).clamp(1.0, 4.0)
}

/// A window that cannot be seen, right above another one.
fn glass(c: &RustConnection, root: Window, over: Window, r: Rect) -> Result<Window> {
    let id = c.generate_id()?;
    let mask = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
    let aux = CreateWindowAux::new().override_redirect(1).event_mask(mask);
    c.create_window(0, id, root, r.x as i16, r.y as i16, r.w.max(1) as u16, r.h.max(1) as u16, 0, WindowClass::INPUT_ONLY, 0, &aux)?;
    c.map_window(id)?;
    c.configure_window(id, &ConfigureWindowAux::new().sibling(over).stack_mode(StackMode::ABOVE))?;
    Ok(id)
}

impl Backend for X11 {
    fn capture(&mut self, skip: Skip) -> Result<Capture> {
        let scale = self.scale;
        let pointer = self.pointer();
        let wins = self.windows(None);
        let own: Vec<Window> = if skip.own { self.wins.iter().filter(|w| w.1.r.x > -10000).map(|w| *w.0).collect() } else { Vec::new() };
        let icons = if skip.icons { self.icons() } else { Vec::new() };
        for w in own.iter().chain(&icons) {
            // With something that blends windows this is enough, and nothing moves.
            self.conn.change_property32(PropMode::REPLACE, *w, self.a._NET_WM_WINDOW_OPACITY, AtomEnum::CARDINAL, &[0])?;
        }
        let soft = self.soft().is_some();
        if !soft {
            own.iter().for_each(|w| drop(self.conn.unmap_window(*w)));
        }
        if !own.is_empty() || !icons.is_empty() {
            self.conn.sync()?;
            std::thread::sleep(Duration::from_millis(if soft { 50 } else { 120 }));
        }
        let mut shots = Vec::new();
        let mut wrong = None;
        for m in self.monitors() {
            match self.read_screen(m) {
                Ok(i) => shots.push(Shot::new(i, pt(m.x, m.y), scale)),
                Err(e) => wrong = Some(e),
            }
        }
        for w in &icons {
            self.conn.delete_property(*w, self.a._NET_WM_WINDOW_OPACITY)?;
        }
        for w in own {
            let a = self.wins.get(&w).map_or(1.0, |w| w.opacity);
            self.opacity(w, a);
            if !soft {
                self.conn.map_window(w)?;
            }
        }
        match wrong {
            Some(e) => Err(e),
            None => Ok(Capture { shots, wins, pointer }),
        }
    }

    fn grab(&mut self, r: Rect) -> Result<Image> {
        self.read_screen(r)
    }

    fn screen_at(&mut self, p: Point) -> (Rect, f32) {
        let m = self.monitors();
        (m.iter().find(|r| r.contains(p)).or(m.first()).copied().unwrap_or(rect(0, 0, 800, 600)), self.scale)
    }

    fn pointer(&mut self) -> Point {
        let q = self.conn.query_pointer(self.root).ok().and_then(|c| c.reply().ok());
        q.map_or(pt(0, 0), |q| pt(q.root_x as i32, q.root_y as i32))
    }

    fn open(&mut self, role: Role, r: Rect) -> Result<WinId> {
        let c = self.conn.clone();
        let id = c.generate_id()?;
        let mut mask = EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY;
        if role == Role::Pin {
            mask |= EventMask::VISIBILITY_CHANGE;
        }
        if role != Role::Mark {
            mask |= EventMask::BUTTON_PRESS
                | EventMask::BUTTON_RELEASE
                | EventMask::POINTER_MOTION
                | EventMask::KEY_PRESS
                | EventMask::KEY_RELEASE
                | EventMask::LEAVE_WINDOW;
        }
        let mut aux =
            CreateWindowAux::new().background_pixmap(x11rb::NONE).border_pixel(0).override_redirect(role.is_popup() as u32).event_mask(mask);
        let soft = if matches!(role, Role::Menu | Role::Panel | Role::Window | Role::Corner | Role::Ghost) { self.soft() } else { None };
        if let Some((_, map)) = soft {
            aux = aux.colormap(map);
        }
        c.create_window(
            if soft.is_some() { 32 } else { self.depth },
            id,
            self.root,
            r.x as i16,
            r.y as i16,
            r.w.max(1) as u16,
            r.h.max(1) as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            soft.map_or(self.visual, |s| s.0),
            &aux,
        )?;
        if soft.is_some() && self.soft_gc == 0 {
            self.soft_gc = c.generate_id()?;
            c.create_gc(self.soft_gc, id, &CreateGCAux::new().graphics_exposures(0))?;
        }
        c.change_property8(PropMode::REPLACE, id, AtomEnum::WM_CLASS, AtomEnum::STRING, b"jie\0Jie\0")?;
        let name = if role == Role::Window { "Jie" } else { "Jie pin" };
        c.change_property8(PropMode::REPLACE, id, self.a._NET_WM_NAME, self.a.UTF8_STRING, name.as_bytes())?;
        if !role.is_popup() {
            c.change_property32(PropMode::REPLACE, id, self.a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[self.a._NET_WM_WINDOW_TYPE_DIALOG])?;
            c.change_property32(PropMode::REPLACE, id, self.a._MOTIF_WM_HINTS, self.a._MOTIF_WM_HINTS, &[2, 0, 0, 0, 0])?;
            c.change_property32(PropMode::REPLACE, id, self.a.WM_PROTOCOLS, AtomEnum::ATOM, &[self.a.WM_DELETE_WINDOW])?;
            // Position and size are ours to say; 1 | 2 | 4 | 8 = given by the user.
            let mut hints = [0u32; 18];
            hints[0] = 15;
            (hints[1], hints[2], hints[3], hints[4]) = (r.x as u32, r.y as u32, r.w as u32, r.h as u32);
            c.change_property32(PropMode::REPLACE, id, AtomEnum::WM_NORMAL_HINTS, AtomEnum::WM_SIZE_HINTS, &hints)?;
            let icon = jie_core::panels::logo_image(64);
            let mut d = vec![64u32, 64];
            d.extend(&icon.px);
            c.change_property32(PropMode::REPLACE, id, self.a._NET_WM_ICON, AtomEnum::CARDINAL, &d)?;
        }
        if matches!(role, Role::Mark | Role::Ghost) {
            c.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, id, 0, 0, &[])?;
        }
        if role == Role::Ghost && soft.is_none() {
            // Nothing to see until something is painted.
            c.shape_rectangles(shape::SO::SET, shape::SK::BOUNDING, ClipOrdering::UNSORTED, id, 0, 0, &[])?;
        }
        c.map_window(id)?;
        if role == Role::Ghost {
            for w in self.wins.iter().filter(|w| w.1.role == Role::Panel) {
                c.configure_window(*w.0, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
            }
        }
        self.wins.insert(id, Win { role, r, soft: soft.is_some(), buf: None, cursor: None, opacity: 1.0, glass: 0 });
        if matches!(role, Role::Overlay | Role::Menu | Role::Window) {
            self.focus.push(id);
        }
        if matches!(role, Role::Overlay | Role::Menu) {
            c.sync()?;
            self.grab_input(id);
        }
        Ok(id)
    }

    fn close(&mut self, id: WinId) {
        let Some(w) = self.wins.remove(&id) else { return };
        let _ = self.conn.destroy_window(id);
        if w.glass != 0 {
            let _ = self.conn.destroy_window(w.glass);
        }
        if let Some(b) = w.buf {
            b.free(&self.conn);
        }
        self.focus.retain(|f| *f != id);
        if self.ime.win == id {
            self.text_input(id, None);
        }
        let holders = self.wins.values().any(|w| matches!(w.role, Role::Overlay | Role::Menu));
        if self.grabbed && !holders {
            self.grabbed = false;
            let _ = self.conn.ungrab_keyboard(x11rb::CURRENT_TIME);
            let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
            if let Some(b) = self.grab_buf.take() {
                b.free(&self.conn);
            }
        }
        let _ = self.conn.sync();
    }

    fn place(&mut self, id: WinId, r: Rect) {
        let Some(w) = self.wins.get_mut(&id) else { return };
        if (w.r.w, w.r.h) != (r.w, r.h)
            && let Some(b) = w.buf.take()
        {
            b.free(&self.conn);
        }
        w.r = r;
        let aux = ConfigureWindowAux::new().x(r.x).y(r.y).width(r.w.max(1) as u32).height(r.h.max(1) as u32);
        for w in [id, w.glass].into_iter().filter(|w| *w != 0) {
            let _ = self.conn.configure_window(w, &aux);
        }
    }

    fn paint(&mut self, id: WinId, areas: &[Rect], f: Paint) {
        let Some(w) = self.wins.get_mut(&id) else { return };
        let len = (w.r.w.max(1) * w.r.h.max(1)) as usize;
        let (r, conn) = (w.r, self.conn.clone());
        let buf = w.buf.get_or_insert_with(|| Pixels::new(&conn, len));
        for a in areas {
            let mut c = Canvas::new(buf.px(), r.w as usize, r);
            c.clip = a.intersect(&r);
            f(&mut c);
            if w.soft && w.role != Role::Ghost {
                linux::round_corners(buf.px(), r.w, r.h, 10.0 * self.scale, a.intersect(&r).offset(-r.x, -r.y));
            }
        }
        if w.role == Role::Ghost && !w.soft {
            // Nobody mixes windows here: only what can be seen is there at all, in whole rows
            // of pixels.
            let mut there = Vec::new();
            for (y, row) in buf.px().chunks(r.w.max(1) as usize).enumerate() {
                let mut x = 0;
                while let Some(from) = row[x..].iter().position(|p| p >> 24 >= 128).map(|n| n + x) {
                    x = row[from..].iter().position(|p| p >> 24 < 128).map_or(row.len(), |n| n + from);
                    there.push(Rectangle { x: from as i16, y: y as i16, width: (x - from) as u16, height: 1 });
                }
            }
            let _ = conn.shape_rectangles(shape::SO::SET, shape::SK::BOUNDING, ClipOrdering::UNSORTED, id, 0, 0, &there);
            // Almost nothing, instead of nothing, asks for the pointer.
            let holds = buf.px()[..len].iter().any(|p| p >> 24 == 1);
            if holds && w.glass == 0 {
                w.glass = glass(&conn, self.root, id, r).unwrap_or(0);
                let cur = w.cursor.take();
                for w in self.wins.iter().filter(|w| w.1.role == Role::Panel) {
                    let _ = conn.configure_window(*w.0, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
                }
                if let Some(c) = cur {
                    self.cursor(id, c);
                }
            } else if !holds && w.glass != 0 {
                let _ = conn.destroy_window(std::mem::take(&mut w.glass));
            }
        }
        self.put(id, areas);
        // The server reads the shared memory later: wait before drawing again.
        let _ = self.conn.sync();
    }

    fn cursor(&mut self, id: WinId, c: Cursor) {
        let Some(w) = self.wins.get_mut(&id) else { return };
        if w.cursor == Some(c) {
            return;
        }
        w.cursor = Some(c);
        let cur = match self.cursors.get(&c) {
            Some(c) => *c,
            None => {
                let x = load_cursor(&self.conn, self.screen, c).unwrap_or(x11rb::NONE);
                self.cursors.insert(c, x);
                x
            }
        };
        let glass = w.glass;
        for w in [id, glass].into_iter().filter(|w| *w != 0) {
            let _ = self.conn.change_window_attributes(w, &ChangeWindowAttributesAux::new().cursor(cur));
        }
    }

    fn text_input(&mut self, id: WinId, caret: Option<Rect>) {
        let Some(c) = caret else {
            if self.typing {
                self.typing = false;
                if let Some(x) = &mut self.xim
                    && self.ime.ready
                {
                    let _ = x.destroy_ic(self.ime.im, self.ime.ic);
                    self.ime.ready = false;
                }
            }
            return;
        };
        let w = self.wins.get(&id).map_or(Rect::EMPTY, |w| w.r);
        let spot = ((c.x - w.x) as i16, (c.bottom() - w.y) as i16);
        let moved = self.ime.spot != spot;
        self.ime.spot = spot;
        if !self.typing {
            self.typing = true;
            self.ime.win = id;
            if self.xim.is_none() {
                self.ime.im = 0;
                self.xim = X11rbClient::init(self.conn.clone(), self.screen, None).ok();
            } else if let Some(x) = &mut self.xim
                && self.ime.im != 0
            {
                let _ = create_ic(x, &self.ime);
            }
        } else if moved
            && self.ime.ready
            && let Some(x) = &mut self.xim
        {
            let at = xim::Point { x: spot.0, y: spot.1 };
            let nested = x
                .build_ic_attributes()
                .nested_list(AttributeName::PreeditAttributes, |b| {
                    b.push(AttributeName::SpotLocation, at);
                })
                .build();
            let _ = x.set_ic_values(self.ime.im, self.ime.ic, nested);
        }
    }

    fn focus(&mut self, id: WinId, on: bool) {
        let to = if on {
            // Not seen yet, it would be refused.
            let _ = self.conn.sync();
            let had = self.conn.get_input_focus().ok().and_then(|f| f.reply().ok()).map_or(0, |f| f.focus);
            self.lent = (id, if self.wins.contains_key(&had) { 0 } else { had });
            id
        } else if self.lent.0 == id {
            std::mem::take(&mut self.lent).1
        } else {
            return;
        };
        // Zero would turn the keyboard off.
        if to != 0 {
            let _ = self.conn.set_input_focus(InputFocus::PARENT, to, x11rb::CURRENT_TIME);
        }
    }

    fn opacity(&mut self, id: WinId, a: f32) {
        if let Some(w) = self.wins.get_mut(&id) {
            w.opacity = a;
        }
        let v = (a as f64 * u32::MAX as f64) as u32;
        let _ = self.conn.change_property32(PropMode::REPLACE, id, self.a._NET_WM_WINDOW_OPACITY, AtomEnum::CARDINAL, &[v]);
    }

    fn click_through(&mut self, id: WinId, on: bool) {
        if on {
            let _ = self.conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, id, 0, 0, &[]);
        } else {
            let _ = self.conn.shape_mask(shape::SO::SET, shape::SK::INPUT, id, 0, 0, x11rb::NONE);
        }
    }

    fn window(&mut self, id: u64) -> Option<Rect> {
        self.windows(Some(id as Window)).first().map(|w| w.rect)
    }

    fn warp(&mut self, p: Point) {
        let _ = self.conn.warp_pointer(x11rb::NONE, self.root, 0, 0, 0, 0, p.x as i16, p.y as i16);
    }

    fn copy_image(&mut self, img: &Image) -> Result<()> {
        let png = encode_png(img, Effort::Instant)?;
        self.clip.own(&self.conn, &self.a, Clip::Png(png))
    }

    fn copy_text(&mut self, s: &str) -> Result<()> {
        self.clip.own(&self.conn, &self.a, Clip::Text(s.into()))
    }

    fn copy_file(&mut self, f: &Path) -> Result<()> {
        self.clip.own(&self.conn, &self.a, linux::file_clip(f))
    }

    fn paste_text(&mut self) -> Option<String> {
        match &self.clip.clip {
            Some(Clip::Text(t)) => Some(t.clone()),
            Some(_) => None,
            None => self.convert(self.a.UTF8_STRING).map(|d| String::from_utf8_lossy(&d).into_owned()),
        }
    }

    fn paste_image(&mut self) -> Option<Image> {
        match &self.clip.clip {
            Some(Clip::Png(d)) => decode_png(d).ok(),
            Some(_) => None,
            None => self.convert(self.a.PNG).and_then(|d| decode_png(&d).ok()),
        }
    }

    fn scroll(&mut self, at: Point, steps: i32, sideways: bool) -> bool {
        if self.pointer() != at {
            self.warp(at);
        }
        let b = if steps > 0 { 5 } else { 4 } + if sideways { 2 } else { 0 };
        for _ in 0..steps.abs() {
            let _ = self.conn.xtest_fake_input(BUTTON_PRESS_EVENT, b, 0, self.root, 0, 0, 0);
            let _ = self.conn.xtest_fake_input(BUTTON_RELEASE_EVENT, b, 0, self.root, 0, 0, 0);
        }
        self.conn.flush().is_ok()
    }

    fn can_scroll(&mut self) -> bool {
        self.conn.xtest_get_version(2, 2).ok().and_then(|c| c.reply().ok()).is_some()
    }

    fn ask_path(&mut self, p: &Path) -> Option<PathBuf> {
        linux::ask_path(p, false)
    }

    fn ask_folder(&mut self, p: &Path) -> Option<PathBuf> {
        linux::ask_path(p, true)
    }

    fn ask_picture(&mut self) -> Option<PathBuf> {
        linux::ask_picture()
    }

    fn open_link(&mut self, url: &str) {
        linux::open_link(url);
    }

    fn open_file(&mut self, f: &Path) {
        linux::open_link(&f.display().to_string());
    }

    fn drag_out(&mut self, id: WinId, f: &Path, small: &Image) -> bool {
        let taken = self.carry(id, f, small);
        let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
        let _ = self.conn.flush();
        taken.unwrap_or(false)
    }

    fn share(&mut self, _: WinId, f: &Path) {
        linux::share(f);
    }

    fn wallpaper(&mut self) -> Option<PathBuf> {
        linux::wallpaper()
    }

    fn file_menu(&mut self, on: bool) -> Result<()> {
        linux::file_menu(on)
    }

    fn hotkeys(&mut self, keys: &[(u32, Hotkey)]) -> Vec<u32> {
        // Caps Lock and Num Lock must not get in the way.
        const LOCKS: [u16; 4] = [0, 2, 16, 18];
        for (_, code, m) in std::mem::take(&mut self.bound) {
            for l in LOCKS {
                let _ = self.conn.ungrab_key(code, self.root, ModMask::from(m | l));
            }
        }
        let mut failed = Vec::new();
        for (id, h) in keys {
            let Some(code) = self.code_for(h.key) else {
                failed.push(*id);
                continue;
            };
            let m = (h.mods.shift as u16) | (h.mods.ctrl as u16) << 2 | (h.mods.alt as u16) << 3 | (h.meta as u16) << 6;
            let cookies: Vec<_> =
                LOCKS.iter().map(|l| self.conn.grab_key(true, self.root, ModMask::from(m | l), code, GrabMode::ASYNC, GrabMode::ASYNC)).collect();
            if cookies.into_iter().filter_map(|c| c.ok()?.check().ok()).count() < LOCKS.len() {
                failed.push(*id);
            }
            self.bound.push((*id, code, m));
        }
        failed
    }

    fn tray(&mut self, on: bool) {
        self.tray = on.then(super::tray::Tray::new).flatten();
    }

    fn filming(&mut self, clock: Option<&str>, keeps: bool) {
        if let Some(t) = &mut self.tray {
            t.filming(clock, keeps);
        }
    }

    fn autostart(&mut self, on: bool) -> Result<()> {
        linux::autostart(on)
    }

    fn after(&mut self, ms: u32, token: u32) {
        self.hub.after(ms, token);
    }

    fn waker(&self) -> Box<dyn Fn() + Send> {
        self.hub.waker()
    }

    fn reader(&mut self) -> bool {
        self.hub.reader().is_some()
    }

    fn describe(&mut self, all: Vec<super::Spoken>) {
        if let Some(r) = self.hub.reader() {
            r.describe(all);
        }
    }

    fn announce(&mut self, words: &str) {
        if let Some(r) = self.hub.reader() {
            r.announce(words);
        }
    }

    fn rest(&mut self) {
        self.hub.rest();
        linux::rest();
    }

    fn quit(&mut self) {
        self.hub.quit = true;
    }
}

fn load_cursor(conn: &RustConnection, screen: usize, c: Cursor) -> Option<xproto::Cursor> {
    let names: &[&str] = match c {
        Cursor::Arrow => &["left_ptr", "default"],
        Cursor::Cross => &["crosshair", "cross"],
        Cursor::Move => &["fleur", "move", "all-scroll"],
        Cursor::Text => &["xterm", "text"],
        Cursor::Hand => &["hand2", "pointer"],
        Cursor::SizeNS => &["sb_v_double_arrow", "ns-resize", "size_ver"],
        Cursor::SizeWE => &["sb_h_double_arrow", "ew-resize", "size_hor"],
        Cursor::SizeNWSE => &["nwse-resize", "size_fdiag", "bottom_right_corner"],
        Cursor::SizeNESW => &["nesw-resize", "size_bdiag", "bottom_left_corner"],
        Cursor::Hidden => &["left_ptr"],
    };
    let db = x11rb::resource_manager::new_from_default(conn).ok()?;
    let h = x11rb::cursor::Handle::new(conn, screen, &db).ok()?.reply().ok()?;
    let themed = names.iter().find_map(|n| h.load_cursor(conn, n).ok().filter(|c| *c != x11rb::NONE));
    themed.or_else(|| {
        // No cursor theme installed: the server's own cursor font.
        let glyph: u16 = match c {
            Cursor::Cross => 34,
            Cursor::Move => 52,
            Cursor::Text => 152,
            Cursor::Hand => 60,
            Cursor::SizeNS => 116,
            Cursor::SizeWE => 108,
            Cursor::SizeNWSE => 14,
            Cursor::SizeNESW => 12,
            _ => 68,
        };
        let (f, k) = (conn.generate_id().ok()?, conn.generate_id().ok()?);
        conn.open_font(f, b"cursor").ok()?;
        conn.create_glyph_cursor(k, f, f, glyph, glyph + 1, 0, 0, 0, !0, !0, !0).ok()?;
        Some(k)
    })
}

// ---- input method protocol ------------------------------------------------------------

fn create_ic(x: &mut XimClient, i: &Ime) -> std::result::Result<(), ClientError> {
    let at = xim::Point { x: i.spot.0, y: i.spot.1 };
    let attrs = x
        .build_ic_attributes()
        .push(AttributeName::InputStyle, InputStyle::PREEDIT_CALLBACKS | InputStyle::STATUS_NOTHING)
        .push(AttributeName::ClientWindow, i.win)
        .push(AttributeName::FocusWindow, i.win)
        .nested_list(AttributeName::PreeditAttributes, |b| {
            b.push(AttributeName::SpotLocation, at);
        })
        .build();
    x.create_ic(i.im, attrs)
}

impl ClientHandler<XimClient> for Ime {
    fn handle_connect(&mut self, c: &mut XimClient) -> std::result::Result<(), ClientError> {
        c.open(&std::env::var("LC_CTYPE").or_else(|_| std::env::var("LANG")).unwrap_or_else(|_| "en_US".into()))
    }

    fn handle_open(&mut self, c: &mut XimClient, im: u16) -> std::result::Result<(), ClientError> {
        self.im = im;
        create_ic(c, self)
    }

    fn handle_create_ic(&mut self, c: &mut XimClient, im: u16, ic: u16) -> std::result::Result<(), ClientError> {
        self.ic = ic;
        self.ready = true;
        c.set_focus(im, ic)
    }

    fn handle_commit(&mut self, _: &mut XimClient, _: u16, _: u16, text: &str) -> std::result::Result<(), ClientError> {
        self.out.push(Input::Preedit(String::new(), 0));
        self.out.push(Input::Text(text.into()));
        Ok(())
    }

    fn handle_forward_event(
        &mut self,
        _: &mut XimClient,
        _: u16,
        _: u16,
        _: xim::ForwardEventFlag,
        e: KeyPressEvent,
    ) -> std::result::Result<(), ClientError> {
        self.back.push(e);
        Ok(())
    }

    fn handle_preedit_draw(
        &mut self,
        _: &mut XimClient,
        _: u16,
        _: u16,
        caret: i32,
        _: i32,
        _: i32,
        status: xim::PreeditDrawStatus,
        text: &str,
        _: Vec<xim::Feedback>,
    ) -> std::result::Result<(), ClientError> {
        let text = if status.contains(xim::PreeditDrawStatus::NO_STRING) { "" } else { text };
        let at = text.char_indices().nth(caret.max(0) as usize).map_or(text.len(), |c| c.0);
        self.out.push(Input::Preedit(text.into(), at));
        Ok(())
    }

    fn handle_preedit_done(&mut self, _: &mut XimClient, _: u16, _: u16) -> std::result::Result<(), ClientError> {
        self.out.push(Input::Preedit(String::new(), 0));
        Ok(())
    }
}
